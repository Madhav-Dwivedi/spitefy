//! Pure wgpu animated Kawarp mesh-warp backdrop renderer with smooth track crossfades.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use egui::{Color32, Rect, Ui};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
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

struct ShaderState {
    curr_rgba: Vec<u8>,
    prev_rgba: Vec<u8>,
    pending_rgba: Option<Vec<u8>>,
    fade_started: Option<Instant>,
}

impl Default for ShaderState {
    fn default() -> Self {
        let len = (BACKDROP_SIZE * BACKDROP_SIZE * 4) as usize;
        let mut blank = Vec::with_capacity(len);
        for _ in 0..(BACKDROP_SIZE * BACKDROP_SIZE) {
            blank.extend_from_slice(&[18, 20, 26, 255]);
        }
        Self {
            curr_rgba: blank.clone(),
            prev_rgba: blank,
            pending_rgba: None,
            fade_started: None,
        }
    }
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
        let blank = [18_u8, 20, 26, 255].repeat((BACKDROP_SIZE * BACKDROP_SIZE) as usize);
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
    state: Arc<Mutex<ShaderState>>,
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

#[derive(Clone, Default)]
pub struct BackdropRenderer {
    state: Arc<Mutex<ShaderState>>,
    has_wgpu: bool,
}

impl BackdropRenderer {
    pub fn register_wgpu(&mut self, render_state: Option<&RenderState>) {
        let Some(rs) = render_state else {
            return;
        };
        let res = WgpuBackdropResources::new(&rs.device, &rs.queue, rs.target_format);
        rs.renderer.write().callback_resources.insert(res);
        self.has_wgpu = true;
    }

    pub fn set_art(&self, art: &ProcessedArt) {
        if art.rgba_64x64.len() != (BACKDROP_SIZE * BACKDROP_SIZE * 4) as usize {
            return;
        }
        let mut st = self.state.lock();
        if st.curr_rgba == art.rgba_64x64 {
            return;
        }
        let prev = std::mem::replace(&mut st.curr_rgba, art.rgba_64x64.clone());
        st.prev_rgba = prev;
        st.pending_rgba = Some(art.rgba_64x64.clone());
        st.fade_started = Some(Instant::now());
    }

    pub fn is_crossfading(&self) -> bool {
        self.state
            .lock()
            .fade_started
            .is_some_and(|t| t.elapsed().as_secs_f32() < CROSSFADE_SECS)
    }

    pub fn paint(&self, ui: &Ui, rect: Rect, params: BackdropParams, fallback_accent: Color32) {
        if rect.width() < 4.0 || rect.height() < 4.0 {
            return;
        }
        match params.style {
            BackdropStyle::Solid => {}
            BackdropStyle::AccentGradient => {
                let wash = Color32::from_rgba_unmultiplied(
                    fallback_accent.r(),
                    fallback_accent.g(),
                    fallback_accent.b(),
                    (params.alpha * 38.0).clamp(6.0, 56.0) as u8,
                );
                let top_band = Rect::from_min_max(
                    rect.min,
                    egui::pos2(rect.right(), rect.top() + (rect.height() * 0.48).min(360.0)),
                );
                let mut mesh = egui::Mesh::default();
                mesh.colored_vertex(top_band.left_top(), wash);
                mesh.colored_vertex(top_band.right_top(), wash);
                mesh.colored_vertex(top_band.right_bottom(), Color32::TRANSPARENT);
                mesh.colored_vertex(top_band.left_bottom(), Color32::TRANSPARENT);
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(0, 2, 3);
                ui.painter().add(mesh);
            }
            BackdropStyle::Kawarp | BackdropStyle::CoverStatic | BackdropStyle::CoverFullbleed => {
                if self.has_wgpu {
                    let effective = if params.style == BackdropStyle::CoverStatic {
                        BackdropParams {
                            warp_intensity: 0.0,
                            rotate: 0.0,
                            ..params
                        }
                    } else {
                        params
                    };
                    let cb = Callback::new_paint_callback(
                        rect,
                        WgpuBackdropCallback {
                            state: Arc::clone(&self.state),
                            params: effective,
                            slot: AtomicUsize::new(0),
                        },
                    );
                    ui.painter().add(cb);
                } else {
                    let tint = Color32::from_rgba_unmultiplied(
                        fallback_accent.r(),
                        fallback_accent.g(),
                        fallback_accent.b(),
                        (params.alpha * 32.0).clamp(8.0, 48.0) as u8,
                    );
                    ui.painter().rect_filled(rect, 0.0, tint);
                }
            }
        }
    }
}
