//! The animated background: the playing cover, blurred and slowly warped.
//!
//! From ytm-rs (`shader.rs`, its wgpu side), GPL-3.0, a port of Kawarp (MIT, Better Lyrics).

use std::sync::{Arc, Mutex};

use crate::art::{Art, SIZE};

/// Squares along each side of the grid the warp is worked out on. The warp's finest noise
/// spans about a window's width, so between corners this close it is all but a straight line.
const GRID: u32 = 64;
const GRID_INDEX_COUNT: u32 = GRID * GRID * 6;
const _: () = assert!((GRID + 1) * (GRID + 1) - 1 <= u16::MAX as u32);

fn grid_index_bytes() -> Vec<u8> {
    let row_width = GRID + 1;
    let mut bytes = Vec::with_capacity(GRID_INDEX_COUNT as usize * 2);
    for y in 0..GRID {
        for x in 0..GRID {
            let top_left = y * row_width + x;
            let top_right = top_left + 1;
            let bottom_left = top_left + row_width;
            let bottom_right = bottom_left + 1;
            for index in [top_left, top_right, bottom_left, bottom_left, top_right, bottom_right] {
                bytes.extend_from_slice(&(index as u16).to_ne_bytes());
            }
        }
    }
    bytes
}

/// The warp is worked out at the corners of a grid, the colors at every pixel.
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
  dim_b: f32,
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
  let g = vec3<f32>(a0.x * x0.x + h.x * x0.y, a0.yz * x12.xz + h.yz * x12.yw);
  return 130.0 * dot(m, g);
}
@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VOut {
  // The index buffer shares each grid vertex between adjacent cells.
  let row_width = GRID + 1u;
  let p = vec2<f32>(f32(vi % row_width), f32(vi / row_width)) / f32(GRID);
  var o: VOut;
  o.uv = vec2<f32>(p.x, 1.0 - p.y);
  o.warp = vec2<f32>(0.0);
  if (u.intensity != 0.0) {
    var uv = (o.uv - 0.5) / u.scale + 0.5;
    if (u.rotate != 0.0) {
      let s = sin(u.rotate);
      let c = cos(u.rotate);
      uv = mat2x2<f32>(c, s, -s, c) * (uv - 0.5) + 0.5;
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

fn grade(rgb: vec3<f32>, vignette: f32) -> vec3<f32> {
  let color = rgb * vignette;
  let gray = dot(color, vec3<f32>(0.299, 0.587, 0.114));
  return (mix(vec3<f32>(gray), color, u.saturation) - 0.5) * u.contrast + 0.5;
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4<f32> {
  var uv = (in.uv - 0.5) / u.scale + 0.5;
  if (u.rotate != 0.0) {
    let s = sin(u.rotate);
    let k = cos(u.rotate);
    uv = mat2x2<f32>(k, s, -s, k) * (uv - 0.5) + 0.5;
  }
  let w = clamp(uv + in.warp, vec2<f32>(0.0), vec2<f32>(1.0));

  let c = in.uv - 0.5;
  let vignette = 1.0 - dot(c, c) * 0.3;
  var color = mix(grade(textureSample(tex_b, samp, w).rgb, vignette) * u.dim_b, grade(textureSample(tex_a, samp, w).rgb, vignette) * u.dim, u.blend);
  color = color + (hash(vec3<f32>(floor(in.uv * u.resolution), floor(u.time * 30.0))) - 0.5) * u.dither;
  return vec4<f32>(color * u.alpha, u.alpha);
}
"#;

pub struct Params {
    pub time: f32,
    /// 0..1 crossfade from the previous texture to the current one.
    pub blend: f32,
    pub intensity: f32,
    pub saturation: f32,
    /// Brightness multiplier (lower behind text-heavy pages).
    pub dim: f32,
    /// `dim` for the previous art, while it fades out: each cover keeps the dimming
    /// worked out for its own brightness.
    pub dim_prev: f32,
    /// Extra zoom (audio-reactive pulse rides on this).
    pub scale: f32,
    pub contrast: f32,
    /// Noise against banding, fractions of full brightness.
    pub dither: f32,
    /// Radians.
    pub rotate: f32,
    /// Under 1, what was painted before shows through (1 replaces it).
    pub alpha: f32,
}

/// The wgpu side, kept in egui-wgpu's callback resources.
struct Wgpu {
    pipeline: wgpu::RenderPipeline,
    indices: wgpu::Buffer,
    tex: [wgpu::Texture; 2],
    /// One for each time the background is drawn in a frame (the page, now playing's layer
    /// and canvas, the sidebar's tint, the bar's cover): every draw's uniforms are written
    /// before any of them is painted, so each needs a buffer of its own.
    draws: Vec<WgpuDraw>,
    /// The next of `draws` to hand out, round and round.
    next: usize,
    cur: usize,
}

struct WgpuDraw {
    uniforms: wgpu::Buffer,
    /// Bind group `i` samples `tex[i]` as the current art and the other as the previous.
    groups: [wgpu::BindGroup; 2],
}

/// More than the background is ever drawn in one frame.
const WGPU_DRAWS: usize = 8;

/// The WGSL `U`: 13 floats, rounded up to its 8-byte alignment.
const UNIFORM_BYTES: usize = 56;

pub struct Background {
    /// The previous art and the new one, both uploaded at the next paint.
    pending: Arc<Mutex<Option<(Art, Art)>>>,
    /// What the two slots hold: a song skipped mid-fade hands over from the mix on screen.
    shown: Mutex<Shown>,
}

impl Background {
    pub fn new(rs: &eframe::egui_wgpu::RenderState) -> Self {
        let device = &rs.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("background"), source: wgpu::ShaderSource::Wgsl(WGSL.replace("GRID_SIZE", &GRID.to_string()).into()) });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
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
            label: Some("background"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                texture(1),
                texture(2),
                wgpu::BindGroupLayoutEntry { binding: 3, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("background"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("background"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState { format: rs.target_format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        use wgpu::util::DeviceExt as _;
        let index_bytes = grid_index_bytes();
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("background warp grid indices"),
            contents: &index_bytes,
            usage: wgpu::BufferUsages::INDEX,
        });
        let tex = [0, 1].map(|_| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("background art"),
                size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("background"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let views = tex.each_ref().map(|t| t.create_view(&Default::default()));
        let draws = (0..WGPU_DRAWS)
            .map(|_| {
                let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("background uniforms"),
                    size: UNIFORM_BYTES as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let groups = [0, 1].map(|i| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("background"),
                        layout: &layout,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[i]) },
                            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[i ^ 1]) },
                            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&sampler) },
                        ],
                    })
                });
                WgpuDraw { uniforms, groups }
            })
            .collect();
        // Both slots start with the idle backdrop.
        let idle = crate::art::idle();
        for t in &tex {
            upload_wgpu(&rs.queue, t, &idle);
        }
        rs.renderer.write().callback_resources.insert(Wgpu { pipeline, indices, tex, draws, next: 0, cur: 0 });
        Self { pending: Default::default(), shown: Default::default() }
    }

    /// Queue new art, to crossfade to from what shows now: `blend` (0..1) of the way from
    /// the previous art to the current.
    pub fn set_art(&self, art: Art, blend: f32) {
        let prev = self.shown.lock().unwrap().hand_over(&art, blend);
        *self.pending.lock().unwrap() = Some((prev, art));
    }

    pub fn paint(&self, painter: &egui::Painter, rect: egui::Rect, p: Params) {
        painter.add(eframe::egui_wgpu::Callback::new_paint_callback(rect, WgpuPaint { pending: self.pending.clone(), rect, p, draw: Default::default() }));
    }
}

struct Shown {
    prev: Art,
    cur: Art,
}

impl Default for Shown {
    fn default() -> Self {
        Self { prev: crate::art::idle(), cur: crate::art::idle() }
    }
}

impl Shown {
    /// `next` comes in with the fade from `prev` to `cur` at `blend`: what fades out is
    /// what's on screen, their mix, so it doesn't snap back to either.
    fn hand_over(&mut self, next: &Art, blend: f32) -> Art {
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * blend).round() as u8;
        let rgba = self.prev.rgba.iter().zip(&self.cur.rgba).map(|(&a, &b)| mix(a, b)).collect();
        let brightness = self.prev.brightness + (self.cur.brightness - self.prev.brightness) * blend;
        self.prev = Art { rgba, accent: self.cur.accent, brightness };
        self.cur = next.clone();
        self.prev.clone()
    }
}

struct WgpuPaint {
    pending: Arc<Mutex<Option<(Art, Art)>>>,
    rect: egui::Rect,
    p: Params,
    /// Which of `Wgpu::draws` this one's uniforms went into.
    draw: std::sync::atomic::AtomicUsize,
}

impl eframe::egui_wgpu::CallbackTrait for WgpuPaint {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &eframe::egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut eframe::egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(s) = resources.get_mut::<Wgpu>() else { return Vec::new() };
        if let Some((prev, art)) = self.pending.lock().unwrap().take() {
            // New art goes into the other slot; the app animates `blend` 0→1.
            s.cur ^= 1;
            upload_wgpu(queue, &s.tex[s.cur], &art);
            upload_wgpu(queue, &s.tex[s.cur ^ 1], &prev);
        }
        let p = &self.p;
        let px = self.rect.size() * screen.pixels_per_point;
        let u = [p.blend, p.time, p.intensity, p.scale, p.saturation, p.dim, px.x, px.y, p.contrast, p.dither, p.rotate, p.alpha, p.dim_prev];
        let draw = s.next;
        s.next = (s.next + 1) % s.draws.len();
        self.draw.store(draw, std::sync::atomic::Ordering::Relaxed);
        // On the stack: this runs for every draw of every frame.
        let mut bytes = [0u8; UNIFORM_BYTES];
        for (b, f) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(u) {
            *b = f.to_ne_bytes();
        }
        queue.write_buffer(&s.draws[draw].uniforms, 0, &bytes);
        Vec::new()
    }

    fn paint(&self, _info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &eframe::egui_wgpu::CallbackResources) {
        let Some(s) = resources.get::<Wgpu>() else { return };
        pass.set_pipeline(&s.pipeline);
        let draw = &s.draws[self.draw.load(std::sync::atomic::Ordering::Relaxed)];
        pass.set_bind_group(0, &draw.groups[s.cur], &[]);
        pass.set_index_buffer(s.indices.slice(..), wgpu::IndexFormat::Uint16);
        pass.draw_indexed(0..GRID_INDEX_COUNT, 0, 0..1);
    }
}

fn upload_wgpu(queue: &wgpu::Queue, tex: &wgpu::Texture, art: &Art) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        &art.rgba,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * SIZE), rows_per_image: Some(SIZE) },
        wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
    );
}
