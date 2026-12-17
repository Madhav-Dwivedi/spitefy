//! Clean-room MIT OpenGL (glow) animated Kawarp-style backdrop renderer with track crossfades.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use egui::{Color32, PaintCallback, Rect, Ui};
use egui_glow::CallbackFn;
use egui_wgpu::{Callback as WgpuCallback, CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
use glow::HasContext;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::art::{BACKDROP_SIZE, ProcessedArt};

const GRID_DIVS: i32 = 24;
const CROSSFADE_SECS: f32 = 0.85;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackdropStyle {
    #[default]
    Kawarp,
    CoverStatic,
    AccentGradient,
    CoverFullbleed,
    Solid,
}

#[derive(Clone, Copy, Debug)]
pub struct BackdropParams {
    pub style: BackdropStyle,
    pub time: f32,
    pub warp_intensity: f32,
    pub scale: f32,
    pub rotate: f32,
    pub saturation: f32,
    pub contrast: f32,
    pub dim: f32,
    pub alpha: f32,
    pub bass_pulse: f32,
}

impl Default for BackdropParams {
    fn default() -> Self {
        Self {
            style: BackdropStyle::Kawarp,
            time: 0.0,
            warp_intensity: 0.32,
            scale: 1.25,
            rotate: 0.0,
            saturation: 1.35,
            contrast: 1.08,
            dim: 0.46,
            alpha: 1.0,
            bass_pulse: 0.0,
        }
    }
}

const VERTEX_SHADER: &str = r#"#version 330 core
uniform float u_time;
uniform float u_intensity;
uniform float u_scale;
uniform float u_rotate;
uniform int u_grid;

out vec2 v_uv;
out vec2 v_warp;

vec3 mod289(vec3 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
vec2 mod289(vec2 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
vec3 permute(vec3 x) { return mod289(((x * 34.0) + 1.0) * x); }

float snoise(vec2 v) {
    const vec4 C = vec4(0.211324865405187, 0.366025403784439, -0.577350269189626, 0.024390243902439);
    vec2 i = floor(v + dot(v, C.yy));
    vec2 x0 = v - i + dot(i, C.xx);
    vec2 i1 = (x0.x > x0.y) ? vec2(1.0, 0.0) : vec2(0.0, 1.0);
    vec4 x12 = x0.xyxy + C.xxzz;
    x12.xy -= i1;
    i = mod289(i);
    vec3 p = permute(permute(i.y + vec3(0.0, i1.y, 1.0)) + i.x + vec3(0.0, i1.x, 1.0));
    vec3 m = max(0.5 - vec3(dot(x0, x0), dot(x12.xy, x12.xy), dot(x12.zw, x12.zw)), 0.0);
    m = m * m;
    m = m * m;
    vec3 x = 2.0 * fract(p * C.www) - 1.0;
    vec3 h = abs(x) - 0.5;
    vec3 ox = floor(x + 0.5);
    vec3 a0 = x - ox;
    m *= 1.79284291400159 - 0.85373472095314 * (a0 * a0 + h * h);
    vec3 g;
    g.x = a0.x * x0.x + h.x * x0.y;
    g.yz = a0.yz * x12.xz + h.yz * x12.yw;
    return 130.0 * dot(m, g);
}

void main() {
    int k = gl_VertexID % 6;
    int q = gl_VertexID / 6;
    vec2 corner = vec2(
        float(k == 1 || k == 4 || k == 5),
        float(k == 2 || k == 3 || k == 5)
    );
    vec2 p = (vec2(float(q % u_grid), float(q / u_grid)) + corner) / float(u_grid);
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
    v_uv = vec2(p.x, 1.0 - p.y);
    v_warp = vec2(0.0);
    if (u_intensity > 0.0001) {
        vec2 uv = (v_uv - 0.5) / max(u_scale, 0.5) + 0.5;
        if (u_rotate != 0.0) {
            float s = sin(u_rotate);
            float c = cos(u_rotate);
            uv = mat2(c, s, -s, c) * (uv - 0.5) + 0.5;
        }
        float t = u_time * 0.14;
        float n1 = snoise(uv * 1.45 + vec2(t, -t * 0.7));
        float n2 = snoise(uv * 2.60 + vec2(-t * 0.9, t * 1.1) + vec2(n1 * 0.45));
        v_warp = vec2(n1 * 0.65 + n2 * 0.35, n2 * 0.65 - n1 * 0.35) * u_intensity * 0.28;
    }
}
"#;

const FRAGMENT_SHADER: &str = r#"#version 330 core
uniform sampler2D u_tex_a;
uniform sampler2D u_tex_b;
uniform float u_blend;
uniform float u_time;
uniform float u_scale;
uniform float u_rotate;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_dim;
uniform float u_alpha;
uniform vec2 u_resolution;

in vec2 v_uv;
in vec2 v_warp;
out vec4 frag_color;

float hash13(vec3 p) {
    p = fract(p * 0.1031);
    p += dot(p, p.zyx + 31.32);
    return fract((p.x + p.y) * p.z);
}

void main() {
    vec2 uv = (v_uv - 0.5) / max(u_scale, 0.5) + 0.5;
    if (u_rotate != 0.0) {
        float s = sin(u_rotate);
        float c = cos(u_rotate);
        uv = mat2(c, s, -s, c) * (uv - 0.5) + 0.5;
    }
    vec2 w = clamp(uv + v_warp, 0.001, 0.999);
    vec3 color = mix(texture(u_tex_b, w).rgb, texture(u_tex_a, w).rgb, u_blend);

    vec2 c = v_uv - 0.5;
    color *= 1.0 - dot(c, c) * 0.34;
    float luma = dot(color, vec3(0.299, 0.587, 0.114));
    color = mix(vec3(luma), color, u_saturation);
    color = (color - 0.5) * u_contrast + 0.5;
    color = clamp(color * u_dim, 0.0, 1.0);
    color += (hash13(vec3(floor(v_uv * u_resolution), floor(u_time * 24.0))) - 0.5) * (1.5 / 255.0);
    frag_color = vec4(color * u_alpha, u_alpha);
}
"#;

const WGSL_SHADER: &str = r#"
struct Uniforms {
    p0: vec4<f32>, // time, intensity, scale, rotate
    p1: vec4<f32>, // blend, saturation, contrast, dim
    p2: vec4<f32>, // alpha, grid_f, res_x, res_y
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var tex_a: texture_2d<f32>;
@group(0) @binding(2) var tex_b: texture_2d<f32>;
@group(0) @binding(3) var tex_sampler: sampler;

struct VertexOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) warp: vec2<f32>,
};

fn mod289_3(x: vec3<f32>) -> vec3<f32> {
    return x - floor(x * (1.0 / 289.0)) * 289.0;
}

fn mod289_2(x: vec2<f32>) -> vec2<f32> {
    return x - floor(x * (1.0 / 289.0)) * 289.0;
}

fn permute(x: vec3<f32>) -> vec3<f32> {
    return mod289_3(((x * 34.0) + 1.0) * x);
}

fn snoise(v: vec2<f32>) -> f32 {
    let C = vec4<f32>(0.211324865405187, 0.366025403784439, -0.577350269189626, 0.024390243902439);
    var i = floor(v + dot(v, C.yy));
    let x0 = v - i + dot(i, C.xx);
    let i1 = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), x0.x > x0.y);
    var x12 = x0.xyxy + C.xxzz;
    x12 = vec4<f32>(x12.xy - i1, x12.zw);
    i = mod289_2(i);
    let p = permute(permute(i.y + vec3<f32>(0.0, i1.y, 1.0)) + i.x + vec3<f32>(0.0, i1.x, 1.0));
    var m = max(vec3<f32>(0.5) - vec3<f32>(dot(x0, x0), dot(x12.xy, x12.xy), dot(x12.zw, x12.zw)), vec3<f32>(0.0));
    m = m * m;
    m = m * m;
    let x = 2.0 * fract(p * C.www) - 1.0;
    let h = abs(x) - 0.5;
    let ox = floor(x + 0.5);
    let a0 = x - ox;
    m = m * (1.79284291400159 - 0.85373472095314 * (a0 * a0 + h * h));
    var g = vec3<f32>(
        a0.x * x0.x + h.x * x0.y,
        a0.y * x12.x + h.y * x12.y,
        a0.z * x12.z + h.z * x12.w,
    );
    return 130.0 * dot(m, g);
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VertexOut {
    let k = vid % 6u;
    let q = vid / 6u;
    let grid = u32(max(u.p2.y, 1.0));
    let corner = vec2<f32>(
        select(0.0, 1.0, k == 1u || k == 4u || k == 5u),
        select(0.0, 1.0, k == 2u || k == 3u || k == 5u),
    );
    let p = (vec2<f32>(f32(q % grid), f32(q / grid)) + corner) / u.p2.y;

    var out: VertexOut;
    out.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(p.x, 1.0 - p.y);
    out.warp = vec2<f32>(0.0, 0.0);

    let intensity = u.p0.y;
    if (intensity > 0.0001) {
        let scale = max(u.p0.z, 0.5);
        let rotate = u.p0.w;
        var uv = (out.uv - 0.5) / scale + 0.5;
        if (rotate != 0.0) {
            let s = sin(rotate);
            let c = cos(rotate);
            uv = mat2x2<f32>(vec2<f32>(c, s), vec2<f32>(-s, c)) * (uv - 0.5) + 0.5;
        }
        let t = u.p0.x * 0.14;
        let n1 = snoise(uv * 1.45 + vec2<f32>(t, -t * 0.7));
        let n2 = snoise(uv * 2.60 + vec2<f32>(-t * 0.9, t * 1.1) + vec2<f32>(n1 * 0.45));
        out.warp = vec2<f32>(n1 * 0.65 + n2 * 0.35, n2 * 0.65 - n1 * 0.35) * intensity * 0.28;
    }
    return out;
}

fn hash13(p_in: vec3<f32>) -> f32 {
    var p = fract(p_in * 0.1031);
    p = p + dot(p, p.zyx + 31.32);
    return fract((p.x + p.y) * p.z);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let scale = max(u.p0.z, 0.5);
    let rotate = u.p0.w;
    var uv = (in.uv - 0.5) / scale + 0.5;
    if (rotate != 0.0) {
        let s = sin(rotate);
        let c = cos(rotate);
        uv = mat2x2<f32>(vec2<f32>(c, s), vec2<f32>(-s, c)) * (uv - 0.5) + 0.5;
    }
    let w = clamp(uv + in.warp, vec2<f32>(0.001), vec2<f32>(0.999));
    let col_b = textureSample(tex_b, tex_sampler, w).rgb;
    let col_a = textureSample(tex_a, tex_sampler, w).rgb;
    var color = mix(col_b, col_a, u.p1.x);

    let c = in.uv - 0.5;
    color = color * (1.0 - dot(c, c) * 0.34);
    let luma = dot(color, vec3<f32>(0.299, 0.587, 0.114));
    color = mix(vec3<f32>(luma), color, u.p1.y);
    color = (color - 0.5) * u.p1.z + 0.5;
    color = clamp(color * u.p1.w, vec3<f32>(0.0), vec3<f32>(1.0));
    let res = vec2<f32>(u.p2.z, u.p2.w);
    color = color + (hash13(vec3<f32>(floor(in.uv * res), floor(u.p0.x * 24.0))) - 0.5) * (1.5 / 255.0);
    let alpha = u.p2.x;
    return vec4<f32>(color * alpha, alpha);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct KawarpUniforms {
    p0: [f32; 4], // time, intensity, scale, rotate
    p1: [f32; 4], // blend, saturation, contrast, dim
    p2: [f32; 4], // alpha, grid_f, res_x, res_y
}

struct WgpuBackdropResources {
    pipeline: wgpu::RenderPipeline,
    tex_a: wgpu::Texture,
    tex_b: wgpu::Texture,
    slots: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    bind_layout: wgpu::BindGroupLayout,
    tex_a_view: wgpu::TextureView,
    tex_b_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    cursor: usize,
}

impl WgpuBackdropResources {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spite_kawarp_wgsl"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(WGSL_SHADER)),
        });

        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("spite_kawarp_bind_layout"),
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
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("spite_kawarp_pipeline_layout"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("spite_kawarp_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let tex_desc = |label: &'static str| wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: BACKDROP_SIZE,
                height: BACKDROP_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        };
        let tex_a = device.create_texture(&tex_desc("spite_kawarp_tex_a"));
        let tex_b = device.create_texture(&tex_desc("spite_kawarp_tex_b"));
        let blank = vec![18_u8, 20, 26, 255].repeat((BACKDROP_SIZE * BACKDROP_SIZE) as usize);
        upload_wgpu_tex(queue, &tex_a, &blank);
        upload_wgpu_tex(queue, &tex_b, &blank);

        let tex_a_view = tex_a.create_view(&wgpu::TextureViewDescriptor::default());
        let tex_b_view = tex_b.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("spite_kawarp_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let mut res = Self {
            pipeline,
            tex_a,
            tex_b,
            slots: Vec::with_capacity(2),
            bind_layout,
            tex_a_view,
            tex_b_view,
            sampler,
            cursor: 0,
        };
        res.ensure_slot(device);
        res.ensure_slot(device);
        res
    }

    fn ensure_slot(&mut self, device: &wgpu::Device) -> usize {
        let idx = self.slots.len();
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("spite_kawarp_uniforms"),
            size: std::mem::size_of::<KawarpUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spite_kawarp_bind_group"),
            layout: &self.bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.tex_a_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.tex_b_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.slots.push((buffer, bind_group));
        idx
    }

    fn next_slot(&mut self, device: &wgpu::Device) -> usize {
        if self.slots.len() < 4 && self.cursor >= self.slots.len() {
            let idx = self.ensure_slot(device);
            self.cursor += 1;
            return idx;
        }
        let idx = self.cursor % self.slots.len();
        self.cursor += 1;
        idx
    }
}

fn upload_wgpu_tex(queue: &wgpu::Queue, tex: &wgpu::Texture, rgba: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(BACKDROP_SIZE * 4),
            rows_per_image: Some(BACKDROP_SIZE),
        },
        wgpu::Extent3d {
            width: BACKDROP_SIZE,
            height: BACKDROP_SIZE,
            depth_or_array_layers: 1,
        },
    );
}

struct WgpuBackdropCallback {
    state: Arc<Mutex<GlState>>,
    params: BackdropParams,
    slot: AtomicUsize,
}

impl CallbackTrait for WgpuBackdropCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen_descriptor: &ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = callback_resources.get_mut::<WgpuBackdropResources>() else {
            return Vec::new();
        };

        let mut st = self.state.lock();
        if let Some(curr_bytes) = st.pending_rgba.take() {
            let prev_bytes = st.prev_rgba.clone();
            upload_wgpu_tex(queue, &res.tex_b, &prev_bytes);
            upload_wgpu_tex(queue, &res.tex_a, &curr_bytes);
        }
        let blend = st
            .fade_started
            .map(|t| (t.elapsed().as_secs_f32() / CROSSFADE_SECS).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        drop(st);

        let scale = self.params.scale + self.params.bass_pulse * 0.08;
        let dim = (self.params.dim + self.params.bass_pulse * 0.08).clamp(0.05, 1.35);
        let uniforms = KawarpUniforms {
            p0: [
                self.params.time,
                self.params.warp_intensity,
                scale,
                self.params.rotate,
            ],
            p1: [
                blend,
                self.params.saturation,
                self.params.contrast,
                dim,
            ],
            p2: [
                self.params.alpha,
                GRID_DIVS as f32,
                screen_descriptor.size_in_pixels[0] as f32,
                screen_descriptor.size_in_pixels[1] as f32,
            ],
        };

        let slot = res.next_slot(device);
        self.slot.store(slot, Ordering::Relaxed);
        queue.write_buffer(&res.slots[slot].0, 0, bytemuck::bytes_of(&uniforms));
        Vec::new()
    }

    fn finish_prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(res) = callback_resources.get_mut::<WgpuBackdropResources>() {
            res.cursor = 0;
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(res) = callback_resources.get::<WgpuBackdropResources>() else {
            return;
        };
        let slot = self.slot.load(Ordering::Relaxed);
        if let Some((_, bind_group)) = res.slots.get(slot) {
            render_pass.set_pipeline(&res.pipeline);
            render_pass.set_bind_group(0, bind_group, &[]);
            render_pass.draw(0..(GRID_DIVS * GRID_DIVS * 6) as u32, 0..1);
        }
    }
}

enum GlResources {
    Ready {
        program: glow::Program,
        vao: glow::VertexArray,
        tex_a: glow::Texture,
        tex_b: glow::Texture,
    },
    Failed,
}

struct GlState {
    res: Option<GlResources>,
    pending_rgba: Option<Vec<u8>>,
    prev_rgba: Vec<u8>,
    curr_rgba: Vec<u8>,
    fade_started: Option<Instant>,
    has_art: bool,
}

impl Default for GlState {
    fn default() -> Self {
        let blank = vec![18, 20, 26, 255].repeat((BACKDROP_SIZE * BACKDROP_SIZE) as usize);
        Self {
            res: None,
            pending_rgba: None,
            prev_rgba: blank.clone(),
            curr_rgba: blank,
            fade_started: None,
            has_art: false,
        }
    }
}

#[derive(Clone, Default)]
pub struct BackdropRenderer {
    state: Arc<Mutex<GlState>>,
    use_wgpu: bool,
}

impl BackdropRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn init_wgpu(&mut self, render_state: &RenderState) {
        self.use_wgpu = true;
        let res = WgpuBackdropResources::new(
            &render_state.device,
            &render_state.queue,
            render_state.target_format,
        );
        render_state
            .renderer
            .write()
            .callback_resources
            .insert(res);
    }

    pub fn set_art(&self, art: &ProcessedArt) {
        let expected = (BACKDROP_SIZE * BACKDROP_SIZE * 4) as usize;
        if art.rgba_64x64.len() != expected {
            return;
        }
        let mut st = self.state.lock();
        if st.curr_rgba == art.rgba_64x64 && st.has_art {
            return;
        }
        st.prev_rgba = st.curr_rgba.clone();
        st.curr_rgba = art.rgba_64x64.clone();
        st.pending_rgba = Some(art.rgba_64x64.clone());
        st.fade_started = Some(Instant::now());
        st.has_art = true;
    }

    pub fn clear_art(&self) {
        let mut st = self.state.lock();
        if !st.has_art {
            return;
        }
        let blank = vec![16, 18, 24, 255].repeat((BACKDROP_SIZE * BACKDROP_SIZE) as usize);
        st.prev_rgba = st.curr_rgba.clone();
        st.curr_rgba = blank.clone();
        st.pending_rgba = Some(blank);
        st.fade_started = Some(Instant::now());
        st.has_art = false;
    }

    pub fn is_crossfading(&self) -> bool {
        let st = self.state.lock();
        st.fade_started
            .is_some_and(|t| t.elapsed().as_secs_f32() < CROSSFADE_SECS)
    }

    /// Paints the animated GLSL backdrop or gradient fallback into `rect`.
    pub fn paint(&self, ui: &Ui, rect: Rect, params: BackdropParams, accent: Color32) {
        if !rect.is_positive() {
            return;
        }
        match params.style {
            BackdropStyle::Solid => {
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(15, 16, 20, (params.alpha * 255.0) as u8),
                );
                return;
            }
            BackdropStyle::AccentGradient => {
                let a = (params.alpha * 80.0).clamp(0.0, 255.0) as u8;
                let tint = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), a);
                ui.painter().rect_filled(rect, 0.0, tint);
                return;
            }
            BackdropStyle::Kawarp | BackdropStyle::CoverStatic | BackdropStyle::CoverFullbleed => {}
        }

        if self.use_wgpu {
            ui.painter().add(WgpuCallback::new_paint_callback(
                rect,
                WgpuBackdropCallback {
                    state: Arc::clone(&self.state),
                    params,
                    slot: AtomicUsize::new(0),
                },
            ));
            return;
        }

        let state = Arc::clone(&self.state);
        let callback = CallbackFn::new(move |info, painter| {
            let gl = painter.gl();
            let mut st = state.lock();
            if st.res.is_none() {
                st.res = Some(init_gl(gl));
            }
            let pending = st.pending_rgba.take();
            let blend = st
                .fade_started
                .map(|t| (t.elapsed().as_secs_f32() / CROSSFADE_SECS).clamp(0.0, 1.0))
                .unwrap_or(1.0);
            let prev = if pending.is_some() {
                Some(st.prev_rgba.clone())
            } else {
                None
            };

            let Some(GlResources::Ready {
                program,
                vao,
                tex_a,
                tex_b,
            }) = st.res.as_ref()
            else {
                return;
            };
            let (program, vao, tex_a, tex_b) = (*program, *vao, *tex_a, *tex_b);
            // SAFETY: all GL calls operate on the current active egui_glow context and restore bindings.
            unsafe {
                if let (Some(curr_bytes), Some(prev_bytes)) = (pending.as_deref(), prev.as_deref()) {
                    upload_tex(gl, tex_b, prev_bytes);
                    upload_tex(gl, tex_a, curr_bytes);
                }

                let prev_prog = gl.get_parameter_i32(glow::CURRENT_PROGRAM);
                let prev_vao = gl.get_parameter_i32(glow::VERTEX_ARRAY_BINDING);
                let was_blend = gl.is_enabled(glow::BLEND);
                let was_scissor = gl.is_enabled(glow::SCISSOR_TEST);

                let vp = info.viewport_in_pixels();
                let clip = info.clip_rect_in_pixels();
                gl.viewport(vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px);
                gl.enable(glow::SCISSOR_TEST);
                gl.scissor(clip.left_px, clip.from_bottom_px, clip.width_px, clip.height_px);

                gl.enable(glow::BLEND);
                gl.blend_func_separate(
                    glow::ONE,
                    glow::ONE_MINUS_SRC_ALPHA,
                    glow::ONE_MINUS_DST_ALPHA,
                    glow::ONE,
                );

                gl.use_program(Some(program));
                gl.bind_vertex_array(Some(vao));

                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex_a));
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex_b));

                let scale = params.scale + params.bass_pulse * 0.08;
                let dim = (params.dim + params.bass_pulse * 0.08).clamp(0.05, 1.35);

                set_i32(gl, program, "u_tex_a", 0);
                set_i32(gl, program, "u_tex_b", 1);
                set_i32(gl, program, "u_grid", GRID_DIVS);
                set_f32(gl, program, "u_blend", blend);
                set_f32(gl, program, "u_time", params.time);
                set_f32(gl, program, "u_intensity", params.warp_intensity);
                set_f32(gl, program, "u_scale", scale);
                set_f32(gl, program, "u_rotate", params.rotate);
                set_f32(gl, program, "u_saturation", params.saturation);
                set_f32(gl, program, "u_contrast", params.contrast);
                set_f32(gl, program, "u_dim", dim);
                set_f32(gl, program, "u_alpha", params.alpha);
                if let Some(loc) = gl.get_uniform_location(program, "u_resolution") {
                    gl.uniform_2_f32(Some(&loc), vp.width_px as f32, vp.height_px as f32);
                }

                gl.draw_arrays(glow::TRIANGLES, 0, GRID_DIVS * GRID_DIVS * 6);

                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, None);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_vertex_array(if prev_vao > 0 {
                    Some(std::mem::transmute::<u32, glow::VertexArray>(prev_vao as u32))
                } else {
                    None
                });
                gl.use_program(if prev_prog > 0 {
                    Some(std::mem::transmute::<u32, glow::Program>(prev_prog as u32))
                } else {
                    None
                });
                if !was_blend {
                    gl.disable(glow::BLEND);
                }
                if !was_scissor {
                    gl.disable(glow::SCISSOR_TEST);
                }
            }
        });

        ui.painter().add(PaintCallback {
            rect,
            callback: Arc::new(callback),
        });
    }

    pub fn destroy(&self, gl: &glow::Context) {
        let mut st = self.state.lock();
        if let Some(GlResources::Ready {
            program,
            vao,
            tex_a,
            tex_b,
        }) = st.res.take()
        {
            // SAFETY: called on the main GL thread during shutdown.
            unsafe {
                gl.delete_program(program);
                gl.delete_vertex_array(vao);
                gl.delete_texture(tex_a);
                gl.delete_texture(tex_b);
            }
        }
    }
}

/// Forces queued OpenGL commands to finish before `swap_buffers` when Windows DWM
/// translucency (Mica/Acrylic) is active, preventing DWM from compositing mid-draw.
pub fn paint_translucent_sync_barrier(ctx: &egui::Context, rect: Rect) {
    if !rect.is_positive() {
        return;
    }
    let callback = CallbackFn::new(|_info, painter| {
        // SAFETY: active OpenGL context owned by egui_glow during frame presentation.
        unsafe {
            painter.gl().finish();
        }
    });
    let layer_id = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("gl_dwm_sync"));
    ctx.layer_painter(layer_id).add(PaintCallback {
        rect: Rect::from_min_size(rect.min, egui::vec2(1.0, 1.0)),
        callback: Arc::new(callback),
    });
}

fn init_gl(gl: &glow::Context) -> GlResources {
    // SAFETY: creates GLSL shaders, VAO, and 2D textures on the active OpenGL context.
    unsafe {
        let compile = |kind: u32, src: &str| -> Result<glow::Shader, String> {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, src);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                let err = gl.get_shader_info_log(shader);
                gl.delete_shader(shader);
                return Err(err);
            }
            Ok(shader)
        };

        let result = (|| -> Result<(glow::Program, glow::VertexArray, glow::Texture, glow::Texture), String> {
            let vs = compile(glow::VERTEX_SHADER, VERTEX_SHADER)?;
            let fs = match compile(glow::FRAGMENT_SHADER, FRAGMENT_SHADER) {
                Ok(fs) => fs,
                Err(err) => {
                    gl.delete_shader(vs);
                    return Err(err);
                }
            };
            let program = gl.create_program()?;
            gl.attach_shader(program, vs);
            gl.attach_shader(program, fs);
            gl.link_program(program);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            if !gl.get_program_link_status(program) {
                let err = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(err);
            }
            let vao = gl.create_vertex_array()?;
            let tex_a = create_backdrop_tex(gl)?;
            let tex_b = create_backdrop_tex(gl)?;
            Ok((program, vao, tex_a, tex_b))
        })();

        match result {
            Ok((program, vao, tex_a, tex_b)) => GlResources::Ready {
                program,
                vao,
                tex_a,
                tex_b,
            },
            Err(err) => {
                log::warn!("spite-visuals: GLSL backdrop disabled ({err})");
                GlResources::Failed
            }
        }
    }
}

unsafe fn create_backdrop_tex(gl: &glow::Context) -> Result<glow::Texture, String> {
    // SAFETY: caller ensures an active OpenGL context.
    unsafe {
        let tex = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        let blank = vec![18_u8, 20, 26, 255].repeat((BACKDROP_SIZE * BACKDROP_SIZE) as usize);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            BACKDROP_SIZE as i32,
            BACKDROP_SIZE as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(&blank)),
        );
        Ok(tex)
    }
}

unsafe fn upload_tex(gl: &glow::Context, tex: glow::Texture, rgba: &[u8]) {
    // SAFETY: `rgba` matches `BACKDROP_SIZE x BACKDROP_SIZE` RGBA8 layout and context is active.
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            0,
            0,
            BACKDROP_SIZE as i32,
            BACKDROP_SIZE as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(rgba)),
        );
    }
}

unsafe fn set_f32(gl: &glow::Context, prog: glow::Program, name: &str, val: f32) {
    // SAFETY: `prog` is active on the current OpenGL context.
    unsafe {
        if let Some(loc) = gl.get_uniform_location(prog, name) {
            gl.uniform_1_f32(Some(&loc), val);
        }
    }
}

unsafe fn set_i32(gl: &glow::Context, prog: glow::Program, name: &str, val: i32) {
    // SAFETY: `prog` is active on the current OpenGL context.
    unsafe {
        if let Some(loc) = gl.get_uniform_location(prog, name) {
            gl.uniform_1_i32(Some(&loc), val);
        }
    }
}
