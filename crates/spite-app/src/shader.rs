//! Animated album-art background (Kawarp GLSL for OpenGL + WGSL for wgpu)
//! and OpenGL Dual-Kawase frosted glass surfaces, adapted from ytm-rs (GPL-3.0).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use eframe::egui_wgpu::{
    Callback, CallbackResources, CallbackTrait, RenderState, ScreenDescriptor,
};
use eframe::glow::{self, HasContext};
use egui::Rect;
use parking_lot::Mutex;

use crate::art::{BACKDROP_SIZE, ProcessedArt};

const GRID: u32 = 64;
const CROSSFADE_SECS: f32 = 0.85;
const WGPU_DRAWS: usize = 8;

const FRAGMENT: &str = r#"
precision highp float;
uniform sampler2D u_a;
uniform sampler2D u_b;
uniform float u_blend;
uniform float u_time;
uniform float u_scale;
uniform float u_saturation;
uniform float u_dim;
uniform float u_contrast;
uniform float u_dither;
uniform float u_rotate;
uniform float u_alpha;
uniform vec2 u_resolution;
IN vec2 v_uv;
IN vec2 v_warp;
#if NEW_SHADER_INTERFACE
out vec4 frag_color;
#define FRAG frag_color
#define TEX texture
#else
#define FRAG gl_FragColor
#define TEX texture2D
#endif

float hash(vec3 p) {
  p = fract(p * 0.1031);
  p += dot(p, p.zyx + 31.32);
  return fract((p.x + p.y) * p.z);
}

void main() {
  vec2 uv = (v_uv - 0.5) / max(u_scale, 0.05) + 0.5;
  if (u_rotate != 0.0) {
    float s = sin(u_rotate), k = cos(u_rotate);
    uv = mat2(k, s, -s, k) * (uv - 0.5) + 0.5;
  }
  vec2 w = clamp(uv + v_warp, 0.0, 1.0);

  vec3 color = mix(TEX(u_b, w).rgb, TEX(u_a, w).rgb, u_blend);

  vec2 c = v_uv - 0.5;
  color *= 1.0 - dot(c, c) * 0.3;
  float gray = dot(color, vec3(0.299, 0.587, 0.114));
  color = mix(vec3(gray), color, u_saturation);
  color = (color - 0.5) * u_contrast + 0.5;
  color *= u_dim;
  color += (hash(vec3(floor(v_uv * u_resolution), floor(u_time * 30.0))) - 0.5) * u_dither;
  color = clamp(color, 0.0, 1.0);
  FRAG = vec4(color * u_alpha, u_alpha);
}
"#;

const VERTEX: &str = r#"
uniform float u_time;
uniform float u_intensity;
uniform float u_scale;
uniform float u_rotate;
uniform float u_grid;
OUT vec2 v_uv;
OUT vec2 v_warp;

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
  m = m * m; m = m * m;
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
  int g = max(int(u_grid + 0.5), 1);
  int k = gl_VertexID % 6;
  int q = gl_VertexID / 6;
  vec2 corner = vec2(float(k == 1 || k == 4 || k == 5), float(k == 2 || k == 3 || k == 5));
  vec2 p = (vec2(float(q % g), float(q / g)) + corner) / float(g);
  v_uv = vec2(p.x, 1.0 - p.y);
  v_warp = vec2(0.0);
  if (u_intensity != 0.0) {
    vec2 uv = (v_uv - 0.5) / max(u_scale, 0.05) + 0.5;
    if (u_rotate != 0.0) {
      float s = sin(u_rotate), c = cos(u_rotate);
      uv = mat2(c, s, -s, c) * (uv - 0.5) + 0.5;
    }
    float t = u_time * 0.05;
    float centerWeight = 1.0 - smoothstep(0.0, 0.7, length(uv - 0.5));
    float n1 = snoise(uv * 0.35 + vec2(t, t * 0.7));
    float n2 = snoise(uv * 0.35 + vec2(-t * 0.8, t * 0.5) + vec2(50.0, 50.0));
    float n3 = snoise(uv * 0.9 + vec2(t * 1.2, -t) + vec2(100.0, 0.0));
    float n4 = snoise(uv * 0.9 + vec2(-t, t * 1.1) + vec2(0.0, 100.0));
    v_warp = vec2(n1 * 0.65 + n3 * 0.35, n2 * 0.65 + n4 * 0.35) * centerWeight * u_intensity;
  }
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const WGSL: &str = r#"
struct U {
  blend: f32,
  time: f32,
  intensity: f32,
  scale: f32,
  saturation: f32,
  dim: f32,
  resolution: vec2<f32>,
  contrast: f32,
  dither: f32,
  rotate: f32,
  alpha: f32,
  grid: u32,
  _pad0: u32,
  _pad1: u32,
  _pad2: u32,
};
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var tex_a: texture_2d<f32>;
@group(0) @binding(2) var tex_b: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;

const GRID: u32 = GRID_SIZEu;

struct VOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) warp: vec2<f32>,
};

fn mod289_3(x: vec3<f32>) -> vec3<f32> { return x - floor(x * (1.0 / 289.0)) * 289.0; }
fn mod289_2(x: vec2<f32>) -> vec2<f32> { return x - floor(x * (1.0 / 289.0)) * 289.0; }
fn permute(x: vec3<f32>) -> vec3<f32> { return mod289_3(((x * 34.0) + 1.0) * x); }
fn snoise(v: vec2<f32>) -> f32 {
  let C = vec4<f32>(0.211324865405187, 0.366025403784439, -0.577350269189626, 0.024390243902439);
  var i = floor(v + dot(v, C.yy));
  let x0 = v - i + dot(i, C.xx);
  var i1 = vec2<f32>(0.0, 1.0);
  if (x0.x > x0.y) { i1 = vec2<f32>(1.0, 0.0); }
  var x12 = x0.xyxy + C.xxzz;
  x12 = vec4<f32>(x12.xy - i1, x12.zw);
  i = mod289_2(i);
  let p = permute(permute(i.y + vec3<f32>(0.0, i1.y, 1.0)) + i.x + vec3<f32>(0.0, i1.x, 1.0));
  var m = max(0.5 - vec3<f32>(dot(x0, x0), dot(x12.xy, x12.xy), dot(x12.zw, x12.zw)), vec3<f32>(0.0));
  m = m * m;
  m = m * m;
  let x = 2.0 * fract(p * C.www) - 1.0;
  let h = abs(x) - 0.5;
  let ox = floor(x + 0.5);
  let a0 = x - ox;
  m = m * (1.79284291400159 - 0.85373472095314 * (a0 * a0 + h * h));
  let g = vec3<f32>(a0.x * x0.x + h.x * x0.y, a0.y * x12.x + h.y * x12.y, a0.z * x12.z + h.z * x12.w);
  return 130.0 * dot(m, g);
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VOut {
  let g = max(u.grid, 1u);
  let k = vi % 6u;
  let q = vi / 6u;
  let corner = vec2<f32>(f32(k == 1u || k == 4u || k == 5u), f32(k == 2u || k == 3u || k == 5u));
  let p = (vec2<f32>(f32(q % g), f32(q / g)) + corner) / f32(g);
  var o: VOut;
  o.uv = vec2<f32>(p.x, 1.0 - p.y);
  o.warp = vec2<f32>(0.0);
  if (u.intensity != 0.0) {
    var uv = (o.uv - 0.5) / max(u.scale, 0.05) + 0.5;
    if (u.rotate != 0.0) {
      let s = sin(u.rotate);
      let c = cos(u.rotate);
      uv = mat2x2<f32>(vec2<f32>(c, s), vec2<f32>(-s, c)) * (uv - 0.5) + 0.5;
    }
    let t = u.time * 0.05;
    let centerWeight = 1.0 - smoothstep(0.0, 0.7, length(uv - 0.5));
    let n1 = snoise(uv * 0.35 + vec2<f32>(t, t * 0.7));
    let n2 = snoise(uv * 0.35 + vec2<f32>(-t * 0.8, t * 0.5) + vec2<f32>(50.0, 50.0));
    let n3 = snoise(uv * 0.9 + vec2<f32>(t * 1.2, -t) + vec2<f32>(100.0, 0.0));
    let n4 = snoise(uv * 0.9 + vec2<f32>(-t, t * 1.1) + vec2<f32>(0.0, 100.0));
    o.warp = vec2<f32>(n1 * 0.65 + n3 * 0.35, n2 * 0.65 + n4 * 0.35) * centerWeight * u.intensity;
  }
  o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
  return o;
}

fn hash(q: vec3<f32>) -> f32 {
  var p = fract(q * 0.1031);
  p = p + dot(p, p.zyx + 31.32);
  return fract((p.x + p.y) * p.z);
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4<f32> {
  var uv = (in.uv - 0.5) / max(u.scale, 0.05) + 0.5;
  if (u.rotate != 0.0) {
    let s = sin(u.rotate);
    let k = cos(u.rotate);
    uv = mat2x2<f32>(vec2<f32>(k, s), vec2<f32>(-s, k)) * (uv - 0.5) + 0.5;
  }
  let w = clamp(uv + in.warp, vec2<f32>(0.0), vec2<f32>(1.0));

  var color = mix(textureSample(tex_b, samp, w).rgb, textureSample(tex_a, samp, w).rgb, u.blend);

  let c = in.uv - 0.5;
  color = color * (1.0 - dot(c, c) * 0.3);
  let gray = dot(color, vec3<f32>(0.299, 0.587, 0.114));
  color = mix(vec3<f32>(gray), color, u.saturation);
  color = (color - 0.5) * u.contrast + 0.5;
  color = color * u.dim;
  color = color + (hash(vec3<f32>(floor(in.uv * u.resolution), floor(u.time * 30.0))) - 0.5) * u.dither;
  color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
  return vec4<f32>(color * u.alpha, u.alpha);
}
"#;

#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub time: f32,
    pub blend: f32,
    pub intensity: f32,
    pub saturation: f32,
    pub dim: f32,
    pub scale: f32,
    pub contrast: f32,
    pub dither: f32,
    pub rotate: f32,
    pub alpha: f32,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            time: 0.0,
            blend: 1.0,
            intensity: 0.30,
            saturation: 1.25,
            dim: 0.45,
            scale: 1.2,
            contrast: 1.05,
            dither: 1.5 / 255.0,
            rotate: 0.0,
            alpha: 1.0,
        }
    }
}

struct Gl {
    program: glow::Program,
    vao: glow::VertexArray,
    tex: [glow::Texture; 2],
    cur: usize,
    loc: [Option<glow::UniformLocation>; 14],
}

const UNIFORMS: [&str; 14] = [
    "u_a",
    "u_b",
    "u_blend",
    "u_time",
    "u_intensity",
    "u_scale",
    "u_saturation",
    "u_dim",
    "u_resolution",
    "u_contrast",
    "u_dither",
    "u_rotate",
    "u_alpha",
    "u_grid",
];

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct WgpuUniforms {
    blend: f32,
    time: f32,
    intensity: f32,
    scale: f32,
    saturation: f32,
    dim: f32,
    res_x: f32,
    res_y: f32,
    contrast: f32,
    dither: f32,
    rotate: f32,
    alpha: f32,
    grid: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

struct WgpuDraw {
    uniforms: wgpu::Buffer,
    groups: [wgpu::BindGroup; 2],
}

struct Wgpu {
    pipeline: wgpu::RenderPipeline,
    tex: [wgpu::Texture; 2],
    draws: Vec<WgpuDraw>,
    next: usize,
    cur: usize,
}

#[derive(Clone, Default)]
pub struct Background {
    gl: Arc<Mutex<Option<Gl>>>,
    pending: Arc<Mutex<Option<ProcessedArt>>>,
    last_rgba: Arc<Mutex<Option<Vec<u8>>>>,
    fade_started: Arc<Mutex<Option<Instant>>>,
    wgpu: bool,
}

impl Background {
    pub fn register(cc: &eframe::CreationContext<'_>) -> Self {
        if let Some(gl) = cc.gl.as_ref() {
            install_glass(gl);
            match Self::new_gl(gl) {
                Ok(bg) => return bg,
                Err(e) => log::warn!("GL background shader failed: {e:#}"),
            }
        }
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            return Self::new_wgpu(rs);
        }
        Self::default()
    }

    pub fn new_wgpu(rs: &RenderState) -> Self {
        let device = &rs.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spite_kawarp_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL.replace("GRID_SIZE", &GRID.to_string()).into()),
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                multisampled: false,
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("spite_kawarp_layout"),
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
                tex_entry(1),
                tex_entry(2),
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
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("spite_kawarp_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: rs.target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let tex = [0, 1].map(|_| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("spite_kawarp_tex"),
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
            })
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("spite_kawarp_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let views = tex.each_ref().map(|t| t.create_view(&Default::default()));
        let draws = (0..WGPU_DRAWS)
            .map(|_| {
                let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("spite_kawarp_uniforms"),
                    size: std::mem::size_of::<WgpuUniforms>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let groups = [0, 1].map(|i| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("spite_kawarp_group"),
                        layout: &layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniforms.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(&views[i]),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::TextureView(&views[i ^ 1]),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: wgpu::BindingResource::Sampler(&sampler),
                            },
                        ],
                    })
                });
                WgpuDraw { uniforms, groups }
            })
            .collect();

        let idle = crate::art::idle();
        for t in &tex {
            upload_wgpu(&rs.queue, t, &idle);
        }
        rs.renderer.write().callback_resources.insert(Wgpu {
            pipeline,
            tex,
            draws,
            next: 0,
            cur: 0,
        });
        Self {
            gl: Default::default(),
            pending: Default::default(),
            last_rgba: Arc::new(Mutex::new(Some(idle.rgba_64x64))),
            fade_started: Default::default(),
            wgpu: true,
        }
    }

    fn new_gl(gl: &glow::Context) -> Result<Self, String> {
        let version = eframe::egui_glow::ShaderVersion::get(gl);
        let header = format!(
            "{}\n#define NEW_SHADER_INTERFACE {}\n#define GRID {GRID}\n{}\n",
            version.version_declaration(),
            version.is_new_shader_interface() as i32,
            if version.is_new_shader_interface() {
                "#define IN in\n#define OUT out"
            } else {
                "#define IN varying\n#define OUT varying"
            }
        );
        unsafe {
            let program = gl.create_program().map_err(|e| e.to_string())?;
            let mut shaders = Vec::new();
            for (kind, src) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, FRAGMENT),
            ] {
                let s = gl.create_shader(kind).map_err(|e| e.to_string())?;
                gl.shader_source(s, &format!("{header}{src}"));
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(format!("shader: {}", gl.get_shader_info_log(s)));
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(format!("link: {}", gl.get_program_info_log(program)));
            }
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
            let vao = gl.create_vertex_array().map_err(|e| e.to_string())?;
            let mk = || -> Result<glow::Texture, String> {
                let t = gl.create_texture().map_err(|e| e.to_string())?;
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                for (p, v) in [
                    (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
                }
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    BACKDROP_SIZE as i32,
                    BACKDROP_SIZE as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                Ok(t)
            };
            let tex = [mk()?, mk()?];
            let loc = UNIFORMS.map(|n| gl.get_uniform_location(program, n));
            let idle = crate::art::idle();
            for t in tex {
                upload_gl(gl, t, &idle);
            }
            Ok(Self {
                gl: Arc::new(Mutex::new(Some(Gl {
                    program,
                    vao,
                    tex,
                    cur: 0,
                    loc,
                }))),
                pending: Default::default(),
                last_rgba: Arc::new(Mutex::new(Some(idle.rgba_64x64))),
                fade_started: Default::default(),
                wgpu: false,
            })
        }
    }

    pub fn set_art(&self, art: &ProcessedArt) {
        if art.rgba_64x64.len() != (BACKDROP_SIZE * BACKDROP_SIZE * 4) as usize {
            return;
        }
        let mut prev = self.last_rgba.lock();
        if prev.as_deref() == Some(art.rgba_64x64.as_slice()) {
            return;
        }
        *prev = Some(art.rgba_64x64.clone());
        drop(prev);
        *self.pending.lock() = Some(art.clone());
        *self.fade_started.lock() = Some(Instant::now());
    }

    pub fn reset_idle(&self) {
        self.set_art(&crate::art::idle());
    }

    pub fn crossfade_blend(&self) -> f32 {
        self.fade_started
            .lock()
            .map(|t| (t.elapsed().as_secs_f32() / CROSSFADE_SECS).clamp(0.0, 1.0))
            .unwrap_or(1.0)
    }

    pub fn is_crossfading(&self) -> bool {
        self.fade_started
            .lock()
            .is_some_and(|t| t.elapsed().as_secs_f32() < CROSSFADE_SECS)
    }

    pub fn paint(&self, painter: &egui::Painter, rect: Rect, mut p: Params) {
        if rect.width() < 2.0 || rect.height() < 2.0 {
            return;
        }
        p.blend = self.crossfade_blend();

        if self.wgpu {
            painter.add(Callback::new_paint_callback(
                rect,
                WgpuPaint {
                    pending: Arc::clone(&self.pending),
                    rect,
                    p,
                    draw: AtomicUsize::new(0),
                },
            ));
            return;
        }

        let (gl_state, pending) = (Arc::clone(&self.gl), Arc::clone(&self.pending));
        let cb = eframe::egui_glow::CallbackFn::new(move |info, painter| {
            let gl = painter.gl();
            let mut guard = gl_state.lock();
            let Some(s) = guard.as_mut() else {
                return;
            };
            unsafe {
                if let Some(art) = pending.lock().take() {
                    s.cur ^= 1;
                    upload_gl(gl, s.tex[s.cur], &art);
                }
                gl.use_program(Some(s.program));
                gl.bind_vertex_array(Some(s.vao));
                let [
                    a,
                    b,
                    blend,
                    time,
                    intensity,
                    scale,
                    saturation,
                    dim,
                    resolution,
                    contrast,
                    dither,
                    rotate,
                    alpha,
                    u_grid,
                ] = s.loc.each_ref();
                let grid = if p.intensity.abs() < 1e-4 { 1 } else { GRID };
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(s.tex[s.cur]));
                gl.uniform_1_i32(a.as_ref(), 0);
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(s.tex[s.cur ^ 1]));
                gl.uniform_1_i32(b.as_ref(), 1);
                gl.active_texture(glow::TEXTURE0);
                gl.uniform_1_f32(blend.as_ref(), p.blend);
                gl.uniform_1_f32(time.as_ref(), p.time);
                gl.uniform_1_f32(intensity.as_ref(), p.intensity);
                gl.uniform_1_f32(scale.as_ref(), p.scale);
                gl.uniform_1_f32(saturation.as_ref(), p.saturation);
                gl.uniform_1_f32(dim.as_ref(), p.dim);
                gl.uniform_1_f32(contrast.as_ref(), p.contrast);
                gl.uniform_1_f32(dither.as_ref(), p.dither);
                gl.uniform_1_f32(rotate.as_ref(), p.rotate);
                gl.uniform_1_f32(alpha.as_ref(), p.alpha);
                gl.uniform_1_f32(u_grid.as_ref(), grid as f32);
                let vp = info.viewport_in_pixels();
                gl.uniform_2_f32(resolution.as_ref(), vp.width_px as f32, vp.height_px as f32);
                gl.draw_arrays(glow::TRIANGLES, 0, (grid * grid * 6) as i32);
            }
        });
        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(cb),
        });
    }

    pub fn destroy(&self, gl: Option<&glow::Context>) {
        if let Some(gl) = gl {
            destroy_glass(gl);
            if let Some(s) = self.gl.lock().take() {
                unsafe {
                    gl.delete_program(s.program);
                    gl.delete_vertex_array(s.vao);
                    for t in s.tex {
                        gl.delete_texture(t);
                    }
                }
            }
        }
    }
}

struct WgpuPaint {
    pending: Arc<Mutex<Option<ProcessedArt>>>,
    rect: Rect,
    p: Params,
    draw: AtomicUsize,
}

impl CallbackTrait for WgpuPaint {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(s) = resources.get_mut::<Wgpu>() else {
            return Vec::new();
        };
        if let Some(art) = self.pending.lock().take() {
            s.cur ^= 1;
            upload_wgpu(queue, &s.tex[s.cur], &art);
        }
        let p = &self.p;
        let px = self.rect.size() * screen.pixels_per_point;
        let grid = if p.intensity.abs() < 1e-4 { 1 } else { GRID };
        let u = WgpuUniforms {
            blend: p.blend,
            time: p.time,
            intensity: p.intensity,
            scale: p.scale,
            saturation: p.saturation,
            dim: p.dim,
            res_x: px.x,
            res_y: px.y,
            contrast: p.contrast,
            dither: p.dither,
            rotate: p.rotate,
            alpha: p.alpha,
            grid,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        };
        let draw = s.next;
        s.next = (s.next + 1) % s.draws.len();
        self.draw.store(draw, Ordering::Relaxed);
        queue.write_buffer(&s.draws[draw].uniforms, 0, bytemuck::bytes_of(&u));
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(s) = resources.get::<Wgpu>() else {
            return;
        };
        let grid = if self.p.intensity.abs() < 1e-4 {
            1
        } else {
            GRID
        };
        pass.set_pipeline(&s.pipeline);
        let draw = &s.draws[self.draw.load(Ordering::Relaxed)];
        pass.set_bind_group(0, &draw.groups[s.cur], &[]);
        pass.draw(0..grid * grid * 6, 0..1);
    }
}

fn upload_wgpu(queue: &wgpu::Queue, tex: &wgpu::Texture, art: &ProcessedArt) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &art.rgba_64x64,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * BACKDROP_SIZE),
            rows_per_image: Some(BACKDROP_SIZE),
        },
        wgpu::Extent3d {
            width: BACKDROP_SIZE,
            height: BACKDROP_SIZE,
            depth_or_array_layers: 1,
        },
    );
}

unsafe fn upload_gl(gl: &glow::Context, tex: glow::Texture, art: &ProcessedArt) {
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
            glow::PixelUnpackData::Slice(Some(&art.rgba_64x64)),
        );
    }
}

// ------------------------------------------------------------------ frosted glass (OpenGL Dual-Kawase)

const GLASS_VERTEX: &str = r#"
OUT vec2 v_uv;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  v_uv = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const GLASS_HEAD: &str = r#"
precision highp float;
IN vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_tex;
uniform vec4 u_src;
uniform vec2 u_step;
uniform vec4 u_lim;
vec4 at(vec2 uv) { return texture(u_tex, clamp(uv, u_lim.xy, u_lim.zw)); }
"#;

const GLASS_DOWN: &str = r#"
void main() {
  vec2 uv = mix(u_src.xy, u_src.zw, v_uv);
  vec4 c = at(uv) * 4.0;
  c += at(uv - u_step) + at(uv + u_step);
  c += at(uv + vec2(u_step.x, -u_step.y)) + at(uv - vec2(u_step.x, -u_step.y));
  frag_color = c / 8.0;
}
"#;

const GLASS_UP: &str = r#"
void main() {
  vec2 uv = mix(u_src.xy, u_src.zw, v_uv);
  vec4 c = at(uv + vec2(-u_step.x * 2.0, 0.0));
  c += at(uv + vec2(-u_step.x, u_step.y)) * 2.0;
  c += at(uv + vec2(0.0, u_step.y * 2.0));
  c += at(uv + vec2(u_step.x, u_step.y)) * 2.0;
  c += at(uv + vec2(u_step.x * 2.0, 0.0));
  c += at(uv + vec2(u_step.x, -u_step.y)) * 2.0;
  c += at(uv + vec2(0.0, -u_step.y * 2.0));
  c += at(uv + vec2(-u_step.x, -u_step.y)) * 2.0;
  frag_color = c / 12.0;
}
"#;

const GLASS_SHOW: &str = r#"
uniform vec2 u_size;
uniform float u_radius;
uniform float u_opacity;
uniform float u_saturate;
uniform float u_contrast;
uniform float u_fade;
uniform float u_bright;
uniform float u_feather;
void main() {
  vec3 c = at(mix(u_src.xy, u_src.zw, v_uv)).rgb;
  float gray = dot(c, vec3(0.299, 0.587, 0.114));
  c = mix(vec3(gray), c, u_saturate);
  c = clamp((c - 0.5) * u_contrast + 0.5, 0.0, 1.0);
  c = min(c * u_bright, vec3(1.0));
  vec2 p = (v_uv - 0.5) * u_size;
  vec2 q = abs(p) - u_size * 0.5 + u_radius;
  float d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - u_radius;
  float a = clamp(0.5 - d, 0.0, 1.0) * u_opacity;
  if (u_fade > 0.0) {
    float t = clamp(v_uv.y * u_size.y / u_fade, 0.0, 1.0);
    a *= t * t * (3.0 - 2.0 * t);
  }
  if (u_feather > 0.0) {
    float x = v_uv.x * u_size.x;
    float t = clamp(min(x, u_size.x - x) / u_feather, 0.0, 1.0);
    a *= t * t * (3.0 - 2.0 * t);
  }
  frag_color = vec4(c * a, a);
}
"#;

#[derive(Clone, Copy)]
pub struct Frost {
    pub look: [f32; 3],
    pub radius: f32,
    pub opacity: f32,
    pub fade: f32,
}

#[derive(Clone, Copy, Default)]
struct Edges {
    contained: bool,
    feather: f32,
}

const LEVELS: usize = 6;

struct GlassProgram {
    program: glow::Program,
    tex: Option<glow::UniformLocation>,
    src: Option<glow::UniformLocation>,
    lim: Option<glow::UniformLocation>,
    step: Option<glow::UniformLocation>,
}

struct GlassGl {
    down: GlassProgram,
    up: GlassProgram,
    show: GlassProgram,
    show_loc: [Option<glow::UniformLocation>; 8],
    vao: glow::VertexArray,
    fbo: glow::Framebuffer,
    tex: [glow::Texture; LEVELS],
    size: [i32; 2],
}

static GLASS: OnceLock<Mutex<Option<GlassGl>>> = OnceLock::new();
static GLASS_ON: AtomicBool = AtomicBool::new(true);

#[allow(dead_code)]
pub fn set_glass_on(on: bool) {
    GLASS_ON.store(on, Ordering::Relaxed);
}

pub fn glass_ready() -> bool {
    GLASS_ON.load(Ordering::Relaxed) && GLASS.get().is_some_and(|g| g.lock().is_some())
}

pub fn install_glass(gl: &glow::Context) {
    if std::env::var_os("SPITE_NO_GLASS").is_some() {
        return;
    }
    match make_glass(gl) {
        Ok(g) => {
            let _ = GLASS.set(Mutex::new(Some(g)));
        }
        Err(e) => log::warn!("frosted glass unavailable: {e}"),
    }
}

pub fn destroy_glass(gl: &glow::Context) {
    if let Some(g) = GLASS.get().and_then(|g| g.lock().take()) {
        unsafe {
            gl.delete_program(g.down.program);
            gl.delete_program(g.up.program);
            gl.delete_program(g.show.program);
            gl.delete_vertex_array(g.vao);
            gl.delete_framebuffer(g.fbo);
            for t in g.tex {
                gl.delete_texture(t);
            }
        }
    }
}

fn make_glass(gl: &glow::Context) -> Result<GlassGl, String> {
    let version = eframe::egui_glow::ShaderVersion::get(gl);
    if !version.is_new_shader_interface() {
        return Err("needs newer OpenGL for glass blur".into());
    }
    let header = format!(
        "{}\n#define IN in\n#define OUT out\n",
        version.version_declaration()
    );
    unsafe {
        let program = |frag: &str| -> Result<GlassProgram, String> {
            let p = gl.create_program().map_err(|e| e.to_string())?;
            let mut shaders = Vec::new();
            for (kind, src) in [
                (glow::VERTEX_SHADER, format!("{header}{GLASS_VERTEX}")),
                (glow::FRAGMENT_SHADER, format!("{header}{GLASS_HEAD}{frag}")),
            ] {
                let s = gl.create_shader(kind).map_err(|e| e.to_string())?;
                gl.shader_source(s, &src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(format!("glass shader: {}", gl.get_shader_info_log(s)));
                }
                gl.attach_shader(p, s);
                shaders.push(s);
            }
            gl.link_program(p);
            if !gl.get_program_link_status(p) {
                return Err(format!("glass link: {}", gl.get_program_info_log(p)));
            }
            for s in shaders {
                gl.detach_shader(p, s);
                gl.delete_shader(s);
            }
            Ok(GlassProgram {
                program: p,
                tex: gl.get_uniform_location(p, "u_tex"),
                src: gl.get_uniform_location(p, "u_src"),
                lim: gl.get_uniform_location(p, "u_lim"),
                step: gl.get_uniform_location(p, "u_step"),
            })
        };
        let (down, up, show) = (
            program(GLASS_DOWN)?,
            program(GLASS_UP)?,
            program(GLASS_SHOW)?,
        );
        let show_loc = [
            "u_size",
            "u_radius",
            "u_opacity",
            "u_saturate",
            "u_contrast",
            "u_fade",
            "u_bright",
            "u_feather",
        ]
        .map(|n| gl.get_uniform_location(show.program, n));
        let vao = gl.create_vertex_array().map_err(|e| e.to_string())?;
        let fbo = gl.create_framebuffer().map_err(|e| e.to_string())?;
        let mut tex = Vec::new();
        for _ in 0..LEVELS {
            let t = gl.create_texture().map_err(|e| e.to_string())?;
            gl.bind_texture(glow::TEXTURE_2D, Some(t));
            for (p, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
            }
            tex.push(t);
        }
        Ok(GlassGl {
            down,
            up,
            show,
            show_loc,
            vao,
            fbo,
            tex: tex.try_into().map_err(|_| "textures".to_string())?,
            size: [0, 0],
        })
    }
}

pub fn frost(painter: &egui::Painter, rect: Rect, f: Frost) {
    frost_with(painter, rect, f, 1.0, Edges::default());
}

#[allow(dead_code)]
pub fn frost_contained(painter: &egui::Painter, rect: Rect, f: Frost, feather: f32) {
    frost_with(
        painter,
        rect,
        f,
        1.0,
        Edges {
            contained: true,
            feather,
        },
    );
}

#[allow(dead_code)]
pub fn frost_bright(painter: &egui::Painter, rect: Rect, f: Frost, bright: f32) {
    frost_with(painter, rect, f, bright, Edges::default());
}

fn frost_with(painter: &egui::Painter, rect: Rect, f: Frost, bright: f32, edges: Edges) {
    if rect.width() < 2.0
        || rect.height() < 2.0
        || crate::win_backdrop::shows()
        || f.opacity <= 0.0
        || f.look[0] <= 0.0
        || !glass_ready()
    {
        return;
    }
    let cb = eframe::egui_glow::CallbackFn::new(move |info, painter| {
        let gl = painter.gl();
        let Some(lock) = GLASS.get() else {
            return;
        };
        let mut guard = lock.lock();
        let Some(g) = guard.as_mut() else {
            return;
        };
        unsafe { draw_frost(gl, g, &info, f, bright, edges) };
    });
    painter.add(egui::PaintCallback {
        rect,
        callback: Arc::new(cb),
    });
}

unsafe fn draw_frost(
    gl: &glow::Context,
    g: &mut GlassGl,
    info: &egui::PaintCallbackInfo,
    f: Frost,
    bright: f32,
    edges: Edges,
) {
    unsafe {
        let [sw, sh] = info.screen_size_px.map(|v| v as i32);
        let vp = info.viewport_in_pixels();
        if sw <= 0 || sh <= 0 || vp.width_px < 2 || vp.height_px < 2 || crate::win_backdrop::shows()
        {
            return;
        }
        // Bucket texture allocation to 256px multiples and only grow on resize to avoid GPU churn.
        let cap_w = ((sw + 255) & !255).max(256);
        let cap_h = ((sh + 255) & !255).max(256);
        if cap_w > g.size[0] || cap_h > g.size[1] {
            g.size = [cap_w.max(g.size[0]), cap_h.max(g.size[1])];
            let [aw, ah] = g.size;
            for (i, t) in g.tex.iter().enumerate() {
                gl.bind_texture(glow::TEXTURE_2D, Some(*t));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    (aw >> (i + 1)).max(1),
                    (ah >> (i + 1)).max(1),
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
            }
        }
        let [aw, ah] = g.size;
        let sigma = (f.look[0] * info.pixels_per_point).max(1.0);
        let n = ((sigma / 1.5).log2().ceil() as i32).clamp(1, LEVELS as i32 - 1) as usize;
        let offset = (sigma / (1.5 * (1u32 << (n - 1)) as f32)).clamp(0.6, 2.0);
        let pad = if edges.contained {
            0
        } else {
            (sigma * 2.5) as i32 + (2 << n)
        };
        let snap = 1 << n;
        let x0 = ((vp.left_px - pad).max(0) / snap) * snap;
        let y0 = ((vp.from_bottom_px - pad).max(0) / snap) * snap;
        let x1 = (((vp.left_px + vp.width_px + pad).min(sw) + snap - 1) / snap * snap).min(sw);
        let y1 =
            (((vp.from_bottom_px + vp.height_px + pad).min(sh) + snap - 1) / snap * snap).min(sh);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let lv = |i: usize| {
            let tw = (aw >> (i + 1)).max(1);
            let th = (ah >> (i + 1)).max(1);
            let a = (x0 >> (i + 1)).clamp(0, tw - 1);
            let b = (y0 >> (i + 1)).clamp(0, th - 1);
            let c = (x1 >> (i + 1)).max(a + 1).min(tw);
            let d = (y1 >> (i + 1)).max(b + 1).min(th);
            (a, b, c, d)
        };
        let tex_size = |i: usize| ((aw >> (i + 1)).max(1) as f32, (ah >> (i + 1)).max(1) as f32);
        let src_box = |i: usize| {
            let (a, b, c, d) = lv(i);
            let (w, h) = tex_size(i);
            [a as f32 / w, b as f32 / h, c as f32 / w, d as f32 / h]
        };
        let lim = |i: usize| {
            let (w, h) = tex_size(i);
            let (lo_x, hi_x, lo_y, hi_y) = if edges.contained {
                let s = (2u32 << i) as f32;
                (
                    vp.left_px.max(0) as f32 / s,
                    (vp.left_px + vp.width_px).min(sw) as f32 / s,
                    vp.from_bottom_px.max(0) as f32 / s,
                    (vp.from_bottom_px + vp.height_px).min(sh) as f32 / s,
                )
            } else {
                let (a, b, c, d) = lv(i);
                (a as f32, c as f32, b as f32, d as f32)
            };
            let inset = |lo: f32, hi: f32| {
                let (lo, hi) = (lo + 0.5, hi - 0.5);
                if lo <= hi {
                    (lo, hi)
                } else {
                    let mid = (lo + hi) * 0.5;
                    (mid, mid)
                }
            };
            let (xl, xh) = inset(lo_x, hi_x);
            let (yl, yh) = inset(lo_y, hi_y);
            [xl / w, yl / h, xh / w, yh / h]
        };
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::BLEND);
        gl.bind_vertex_array(Some(g.vao));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(g.fbo));
        gl.framebuffer_texture_2d(
            glow::DRAW_FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(g.tex[0]),
            0,
        );
        if gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.enable(glow::BLEND);
            gl.enable(glow::SCISSOR_TEST);
            return;
        }
        let (a, b, c, d) = lv(0);
        gl.blit_framebuffer(
            x0,
            y0,
            x1,
            y1,
            a,
            b,
            c,
            d,
            glow::COLOR_BUFFER_BIT,
            glow::LINEAR,
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(g.fbo));
        let set = |p: &GlassProgram, src: [f32; 4], lim: [f32; 4], step: [f32; 2]| {
            gl.use_program(Some(p.program));
            gl.uniform_1_i32(p.tex.as_ref(), 0);
            gl.uniform_4_f32(p.src.as_ref(), src[0], src[1], src[2], src[3]);
            gl.uniform_4_f32(p.lim.as_ref(), lim[0], lim[1], lim[2], lim[3]);
            gl.uniform_2_f32(p.step.as_ref(), step[0], step[1]);
        };
        for i in 1..n {
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(g.tex[i]),
                0,
            );
            let (a, b, c, d) = lv(i);
            gl.viewport(a, b, c - a, d - b);
            gl.bind_texture(glow::TEXTURE_2D, Some(g.tex[i - 1]));
            let (w, h) = tex_size(i - 1);
            set(
                &g.down,
                src_box(i - 1),
                lim(i - 1),
                [offset / w, offset / h],
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        for i in (0..n.saturating_sub(1)).rev() {
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(g.tex[i]),
                0,
            );
            let (a, b, c, d) = lv(i);
            gl.viewport(a, b, c - a, d - b);
            gl.bind_texture(glow::TEXTURE_2D, Some(g.tex[i + 1]));
            let (w, h) = tex_size(i + 1);
            set(
                &g.up,
                src_box(i + 1),
                lim(i + 1),
                [offset * 0.5 / w, offset * 0.5 / h],
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.enable(glow::BLEND);
        gl.enable(glow::SCISSOR_TEST);
        let clip = info.clip_rect_in_pixels();
        gl.scissor(
            clip.left_px,
            clip.from_bottom_px,
            clip.width_px,
            clip.height_px,
        );
        gl.viewport(vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px);
        gl.bind_texture(glow::TEXTURE_2D, Some(g.tex[0]));
        let (w, h) = tex_size(0);
        let src = [
            vp.left_px as f32 * 0.5 / w,
            vp.from_bottom_px as f32 * 0.5 / h,
            (vp.left_px + vp.width_px) as f32 * 0.5 / w,
            (vp.from_bottom_px + vp.height_px) as f32 * 0.5 / h,
        ];
        set(&g.show, src, lim(0), [0.0, 0.0]);
        let ppp = info.pixels_per_point;
        let [
            size,
            radius,
            opacity,
            saturate,
            contrast,
            fade,
            brightness,
            feather,
        ] = g.show_loc.each_ref();
        gl.uniform_2_f32(size.as_ref(), vp.width_px as f32, vp.height_px as f32);
        gl.uniform_1_f32(
            radius.as_ref(),
            (f.radius * ppp).min(vp.width_px.min(vp.height_px) as f32 / 2.0),
        );
        gl.uniform_1_f32(opacity.as_ref(), f.opacity.clamp(0.0, 1.0));
        gl.uniform_1_f32(saturate.as_ref(), f.look[1]);
        gl.uniform_1_f32(contrast.as_ref(), f.look[2]);
        gl.uniform_1_f32(fade.as_ref(), f.fade * ppp);
        gl.uniform_1_f32(brightness.as_ref(), bright);
        gl.uniform_1_f32(feather.as_ref(), edges.feather * ppp);
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }
}
