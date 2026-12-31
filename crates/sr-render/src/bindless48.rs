// SPDX-License-Identifier: Apache-2.0
//! perf48: STILWATER_PERF48_BINDLESS=1 - world solid/layer draws read their diffuse + normal maps from
//! ONE bind group holding a texture binding array (slots kept across frames); the per-draw pair
//! travels as a per-instance vertex attribute (location 5, (diffuse slot, normal slot)) fetched from a
//! pair table at first_instance (DX12 instance_index ignores first_instance - first try showed slot 0
//! everywhere) -> flat varyings. Same draws, same order, same shader maths as the PAIR path (shader.wgsl text with the
//! texture reads redirected). Needs TEXTURE_BINDING_ARRAY + non-uniform indexing + partially bound
//! (RTX 4060 DX12: all true). Default OFF = PAIR path. Night layers keep the old pipeline + groups.
use super::*;

/// perf48: binding-array capacity (slots); 16 bits each in first_instance.
pub(crate) const CAP48: u32 = 8192;
/// perf48: pair-table entries (instance vertex buffer, 8 bytes each).
const PAIRS48: u32 = 65536;
const ATTR48: [wgpu::VertexAttribute; 1] = [wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32x2, offset: 0, shader_location: 5 }];

pub(crate) fn perf48_bl_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF48_BINDLESS").as_deref() == Ok("1"))
}

/// perf48: STILWATER_PERF48_BLDIAG bug-hunt modes (1 bindless solids only, 2 bindless layers only, 3 slots from the top, 4 rewrite pair table every frame).
fn diag48() -> u8 {
    static D: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var("STILWATER_PERF48_BLDIAG").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// perf48: STILWATER_PERF48_BLMDI=1 (with BINDLESS=1): consecutive same-pipeline/block bindless runs as one multi-draw.
pub(crate) fn perf48_blmdi_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| perf48_bl_on() && std::env::var("STILWATER_PERF48_BLMDI").as_deref() == Ok("1"))
}

fn abflip48() -> Option<u32> {
    static V: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF48_ABFLIP").ok().and_then(|v| v.trim().parse().ok()).filter(|&n: &u32| n > 0))
}

#[derive(Default)]
struct Ab48 { frame: u64, last: Option<std::time::Instant>, prev_on: bool, n: [u64; 2], frame_ms: [f64; 2], enc: [[f64; 5]; 2], hitch: [u64; 2], hitch_ms: [f64; 2] } // qa50: hitch = frame > 20 ms
static AB48: std::sync::Mutex<Option<Ab48>> = std::sync::Mutex::new(None);
/// qa50 (log-only): time + new-texture count of the last bindless group rebuild, to match hitches to rebuilds.
static RB50: std::sync::Mutex<Option<(std::time::Instant, usize, u32)>> = std::sync::Mutex::new(None);
static HL50: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// perf48: ABFLIP bookkeeping; returns whether this frame uses bindless. The first 10 frames of each
/// window are not counted (mode switch settling).
fn ab48_step(n: u32) -> bool {
    let Ok(mut g) = AB48.lock() else { return true };
    let a = g.get_or_insert_with(Ab48::default);
    let now = std::time::Instant::now();
    let on = (a.frame / n as u64) % 2 == 0;
    if let Some(l) = a.last {
        let prev_frame = a.frame - 1;
        if prev_frame % n as u64 >= 10 {
            let m = if a.prev_on { 1 } else { 0 };
            let e = crate::last_enc_ms();
            a.n[m] += 1;
            a.frame_ms[m] += (now - l).as_secs_f64() * 1000.0;
            let fm = (now - l).as_secs_f64() * 1000.0; if fm > 20.0 { a.hitch[m] += 1; a.hitch_ms[m] += fm; if HL50.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 60 { let rb = RB50.lock().ok().and_then(|g| *g); log::info!("qa50 hitch {:.1} ms frame {} mode {} | last rebuild {:?} ms ago (slots {:?}, rebuild #{:?})", fm, prev_frame, if a.prev_on { "BL" } else { "PAIR" }, rb.map(|r| r.0.elapsed().as_millis()), rb.map(|r| r.1), rb.map(|r| r.2)); } } // qa50
            for i in 0..5 { a.enc[m][i] += e[i] as f64; }
        }
    }
    if a.frame > 0 && a.frame % (n as u64 * 20) == 0 && a.n[0] > 0 && a.n[1] > 0 {
        let f = |m: usize| { let k = a.n[m] as f64; (a.frame_ms[m] / k, a.enc[m].map(|v| v / k)) };
        let (f0, e0) = f(0);
        let (f1, e1) = f(1);
        log::info!("perf48 ABFLIP {}: PAIR frame {:.3} ms enc [{:.2} {:.2} {:.2} {:.2} {:.2}] sum {:.2} (n {}) | BINDLESS{} frame {:.3} ms enc [{:.2} {:.2} {:.2} {:.2} {:.2}] sum {:.2} (n {}) | delta frame {:+.3} enc {:+.2}",
            n, f0, e0[0], e0[1], e0[2], e0[3], e0[4], e0.iter().sum::<f64>(), a.n[0], if perf48_blmdi_on() { "+MDI" } else { "" }, f1, e1[0], e1[1], e1[2], e1[3], e1[4], e1.iter().sum::<f64>(), a.n[1], f1 - f0, e1.iter().sum::<f64>() - e0.iter().sum::<f64>());
        log::info!("perf48 ABFLIP hitches (qa50, >20 ms): PAIR {} frames {:.0} ms -> clean frame {:.3} | BINDLESS {} frames {:.0} ms -> clean frame {:.3}", a.hitch[0], a.hitch_ms[0], (a.frame_ms[0] - a.hitch_ms[0]) / (a.n[0] - a.hitch[0]).max(1) as f64, a.hitch[1], a.hitch_ms[1], (a.frame_ms[1] - a.hitch_ms[1]) / (a.n[1] - a.hitch[1]).max(1) as f64);
        *a = Ab48 { frame: a.frame, last: a.last, prev_on: a.prev_on, ..Default::default() };
    }
    a.last = Some(now);
    a.prev_on = on;
    a.frame += 1;
    on
}

/// perf48: STILWATER_PERF48_ENCFIRST=1: create the main command encoder before the shadow worker threads start.
pub(crate) fn perf48_encfirst_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF48_ENCFIRST").as_deref() == Ok("1"))
}

static SUB48: std::sync::Mutex<(u32, [f64; 4])> = std::sync::Mutex::new((0, [0.0; 4]));
/// perf48: split of the encode time before the main pass (te0..te1): [shadow_frame, spawn shadow threads,
/// serial shadows, main encoder creation] - averaged, logged every 600 frames.
pub(crate) fn sub48(v: [f32; 4]) {
    let Ok(mut g) = SUB48.lock() else { return };
    g.0 += 1;
    for i in 0..4 { g.1[i] += v[i] as f64; }
    if g.0 >= 600 {
        let k = g.0 as f64;
        log::info!("perf48 pre-main ms: shadow_frame {:.3} spawn {:.3} serial {:.3} encoder {:.3} (encfirst {})", g.1[0] / k, g.1[1] / k, g.1[2] / k, g.1[3] / k, perf48_encfirst_on());
        *g = (0, [0.0; 4]);
    }
}

pub(crate) fn bl48_features() -> wgpu::Features {
    wgpu::Features::TEXTURE_BINDING_ARRAY | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING | wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY
}

/// perf48: world shader text with tex/ntex replaced by one binding array indexed per draw.
pub(crate) fn world_bl48_source() -> Option<String> {
    let mut s = world_source().replace("\r\n", "\n");
    let reps: [(&str, String, usize); 11] = [
        ("@group(1) @binding(0) var tex: texture_2d<f32>;", format!("@group(1) @binding(0) var texs: binding_array<texture_2d<f32>, {CAP48}>;"), 1),
        ("@group(2) @binding(0) var ntex: texture_2d<f32>;", String::new(), 1),
        ("@group(2) @binding(1) var nsamp: sampler;", String::new(), 1),
        ("    @location(4) uv2: vec2<f32>,\n};", "    @location(4) uv2: vec2<f32>,\n    @location(5) tp: vec2<u32>,\n};".into(), 1),
        ("    @location(3) uv_b: vec2<f32>,\n};", "    @location(3) uv_b: vec2<f32>,\n    @location(4) @interpolate(flat) td: u32,\n    @location(5) @interpolate(flat) tn: u32,\n};".into(), 1),
        ("    o.uv_b = uv_b;\n", "    o.uv_b = uv_b;\n    o.td = v.tp.x;\n    o.tn = v.tp.y;\n".into(), 1),
        ("textureSample(tex, samp, i.uv).a < g.fill_dir.w", "textureSample(texs[0], samp, i.uv).a < g.fill_dir.w".into(), 1), // shadow cutout (not used by these pipelines)
        ("textureSample(tex, samp,", "textureSample(texs[i.td], samp,".into(), 0),
        ("textureSample(ntex, nsamp,", "textureSample(texs[i.tn], samp,".into(), 0),
        ("textureLoad(ntex,", "textureLoad(texs[i.tn],".into(), 0), // car132: drive127 WINSPEC127 spec127 reads the 2x1 param map
        ("textureDimensions(ntex)", "textureDimensions(texs[i.tn])".into(), 0), // car132: fs_night WINSPEC127 test
    ];
    for (a, b, n) in reps.iter() {
        let c = s.matches(a).count();
        if (*n > 0 && c != *n) || c == 0 { log::warn!("perf48: bindless shader anchor {:?} found {} times", a, c); return None; }
        s = s.replace(a, b);
    }
    if s.contains("textureSample(tex,") || s.contains("(ntex") || s.contains("ntex,") { return None; } // car132: code uses only (a sky85 comment names ntex)
    Some(s)
}

pub(crate) struct Bl48 {
    layout: wgpu::BindGroupLayout,
    opaque: wgpu::RenderPipeline,
    cutout: wgpu::RenderPipeline,
    decal1: wgpu::RenderPipeline,
    decal2: wgpu::RenderPipeline,
    decal0: wgpu::RenderPipeline,
    terrain: wgpu::RenderPipeline,
    terrain0: wgpu::RenderPipeline,
    /// (diffuse slot, normal slot) per pair index; read as instance attribute at first_instance.
    pairs_buf: wgpu::Buffer,
    /// perf48 BLMDI indirect args (buffer, capacity bytes).
    mdi: std::sync::Mutex<Option<(wgpu::Buffer, u64)>>,
    st: std::sync::Mutex<St48>,
}

#[derive(Default)]
struct St48 {
    /// texture ptr -> (slot, pin). The Arc pins the texture so a pointer is never reused while slotted.
    /// bool = the texture is in the CURRENT group (slots assigned after the last rebuild are not).
    slots: HashMap<usize, (u32, Arc<GpuTexture>, bool)>,
    free: Vec<u32>,
    next: u32,
    group: Option<wgpu::BindGroup>,
    dirty: bool,
    frames: u32,
    rebuilds: u32,
    rebuild_us: u128,
    fallbacks: u32,
    pairs: HashMap<(u32, u32), u32>,
    last_build: u32,
    late_draws: u64,
    gsets: u64, // qa50: bindless group (re)sets, i.e. old->bindless switches
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn make_bl48(device: &wgpu::Device, globals_layout: &wgpu::BindGroupLayout, shadow_layout: &wgpu::BindGroupLayout, color_format: wgpu::TextureFormat, samples: u32, cull: Option<wgpu::Face>, decal_bias: wgpu::DepthBiasState, vertex_layout: &[wgpu::VertexBufferLayout<'_>]) -> Option<Bl48> {
    if !perf48_bl_on() { return None; }
    if !device.features().contains(bl48_features()) { log::warn!("perf48: BINDLESS asked but the device lacks binding-array features - PAIR path"); return None; }
    let Some(src) = world_bl48_source() else { log::warn!("perf48: bindless shader anchors moved - PAIR path"); return None };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("world perf48 bindless"), source: wgpu::ShaderSource::Wgsl(crate::samp176::source(src).into()) });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("perf48 texture array"),
        entries: &crate::samp176::layout(&[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: std::num::NonZeroU32::new(CAP48) },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
        ]),
    });
    let mut vl: Vec<wgpu::VertexBufferLayout<'_>> = vertex_layout.to_vec();
    vl.push(wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Instance, attributes: &ATTR48 });
    let vertex_layout = &vl[..];
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("world perf48 bindless"), bind_group_layouts: &[Some(globals_layout), Some(&layout), None, Some(shadow_layout)], immediate_size: 0 });
    // same states as make_pair47 / Renderer::new make_with(P { .. })
    let make = |label: &str, vs: &str, fs: &str, blend: Option<wgpu::BlendState>, depth_write: bool, cull: Option<wgpu::Face>, bias: wgpu::DepthBiasState, a2c: bool| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(), buffers: vertex_layout },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode: cull, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH_FORMAT, depth_write_enabled: Some(depth_write), depth_compare: Some(wgpu::CompareFunction::GreaterEqual), stencil: Default::default(), bias }),
            multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: a2c && samples > 1 },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format: color_format, blend, write_mask: wgpu::ColorWrites::ALL })] }),
            multiview_mask: None,
            cache: None,
        })
    };
    let none = wgpu::DepthBiasState::default();
    let ab = Some(wgpu::BlendState::ALPHA_BLENDING);
    log::info!("perf48: world bindless texture array ON (STILWATER_PERF48_BINDLESS=1, {CAP48} slots)");
    Some(Bl48 {
        opaque: make("opaque perf48", "vs_main", "fs_opaque", None, true, cull, none, false),
        cutout: make("cutout perf48", "vs_main", if samples > 1 { "fs_cutout_a2c" } else { "fs_cutout" }, None, true, None, decal_bias, true),
        decal1: make("decal1 perf48", "vs_layer1", "fs_layer", ab, false, cull, decal_bias, false),
        decal2: make("decal2 perf48", "vs_layer2", "fs_layer", ab, false, cull, decal_bias, false),
        decal0: make("decal0 perf48", "vs_main", "fs_layer", ab, false, None, decal_bias, false),
        terrain: make("terrain perf48", "vs_terrain", "fs_terrain", ab, false, cull, decal_bias, false),
        terrain0: make("terrain0 perf48", "vs_terrain0", "fs_terrain", ab, false, cull, decal_bias, false),
        layout,
        pairs_buf: device.create_buffer(&wgpu::BufferDescriptor { label: Some("perf48 pair table"), size: PAIRS48 as u64 * 8, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
        mdi: std::sync::Mutex::new(None),
        st: std::sync::Mutex::new(St48::default()),
    })
}

impl St48 {
    /// (slot, in current group)
    fn slot(&mut self, t: &Arc<GpuTexture>) -> Option<(u32, bool)> {
        let k = Arc::as_ptr(t) as usize;
        if let Some((s, _, b)) = self.slots.get(&k) { return Some((*s, *b)); }
        let s = if let Some(s) = self.free.pop() { s } else if self.next < CAP48 { self.next += 1; if diag48() == 3 { CAP48 - self.next } else { self.next - 1 } } else { return None };
        self.slots.insert(k, (s, t.clone(), false));
        self.dirty = true;
        Some((s, false))
    }
}

impl Renderer {
    /// perf48: world runs through the bindless pipelines. None = not available this frame (caller uses PAIR).
    pub(crate) fn world_bl48(&self, pass: &mut wgpu::RenderPass<'_>, visible: &[&GpuMesh], solid: &[Run47], layers: &[Run47]) -> Option<usize> {
        // STILWATER_PERF48_BLDIAG=1: bindless solids + PAIR layers; =2: PAIR solids + bindless layers (bug hunt)
        // STILWATER_PERF48_ABFLIP=N: same-process A/B - bindless for N frames, then PAIR for N frames, ...;
        // frame interval + encode ms (last_enc_ms of the previous frame) summed per mode, logged every 20 windows.
        if let Some(n) = abflip48() {
            let on = ab48_step(n);
            if !on { return None; }
        }
        match diag48() {
            1 => { let n = self.world_bl48_inner(pass, visible, solid, &[])?; Some(n + self.world_pair47(pass, &mut DrawState::default(), visible, &[], layers)) }
            2 => { let n = self.world_pair47(pass, &mut DrawState::default(), visible, solid, &[]); Some(n + self.world_bl48_inner(pass, visible, &[], layers).unwrap_or_else(|| self.world_pair47(pass, &mut DrawState::default(), visible, &[], layers))) }
            _ => self.world_bl48_inner(pass, visible, solid, layers),
        }
    }

    fn world_bl48_inner(&self, pass: &mut wgpu::RenderPass<'_>, visible: &[&GpuMesh], solid: &[Run47], layers: &[Run47]) -> Option<usize> {
        let bx = self.bl48.as_ref()?;
        let mut st = bx.st.lock().ok()?;
        st.frames += 1;
        if st.frames % 60 == 0 {
            // unpin textures no mesh holds any more (only we do) so streamed-out textures free VRAM
            let before = st.slots.len();
            let mut freed = Vec::new();
            st.slots.retain(|_, (s, t, _)| { let keep = Arc::strong_count(t) > 1; if !keep { freed.push(*s); } keep });
            st.free.extend(freed);
            if st.slots.len() != before { st.dirty = true; }
        }
        // slots for every texture this frame (before any pass command, so a full array can still fall back)
        // u32::MAX = draw this run on the old two-group pipeline (texture not in the group yet / Night)
        let mut ids: Vec<u32> = Vec::with_capacity(solid.len() + layers.len());
        for r in solid.iter().chain(layers.iter()) {
            let d = &visible[r.1].draws[r.2];
            if d.kind == DrawKind::Night { ids.push(u32::MAX); continue; }
            let (Some((a, ia)), Some((b, ib))) = (st.slot(&d.texture), st.slot(&d.normal)) else {
                st.fallbacks += 1;
                if st.fallbacks % 100 == 1 { log::warn!("perf48: bindless array full ({} slots) - PAIR path this frame", st.slots.len()); }
                return None;
            };
            if !(ia && ib) { ids.push(u32::MAX); continue; }
            let n = st.pairs.len() as u32;
            if n >= PAIRS48 && !st.pairs.contains_key(&(a, b)) { st.pairs.clear(); return None; } // rare: start over next frame (PAIR path this frame)
            let n = st.pairs.len() as u32;
            let k = *st.pairs.entry((a, b)).or_insert_with(|| { self.queue.write_buffer(&bx.pairs_buf, n as u64 * 8, bytemuck::cast_slice(&[a, b])); n });
            ids.push(k);
        }
        if diag48() == 4 {
            let mut all = vec![[0u32; 2]; st.pairs.len()];
            for (&(a, b), &k) in st.pairs.iter() { all[k as usize] = [a, b]; }
            self.queue.write_buffer(&bx.pairs_buf, 0, bytemuck::cast_slice(&all));
        }
        // Rebuild with ALL CAP48 views (a partially bound array, fewer views than the layout count, gave
        // wrong road/decal textures on DX12 - jobs 5455/5456 vs 5457), at most every 30 frames; runs whose
        // textures came in since the last rebuild use the old pipelines meanwhile (same maths).
        if st.group.is_none() || (st.dirty && st.frames.wrapping_sub(st.last_build) >= 30) {
            let t0 = std::time::Instant::now();
            let n = CAP48 as usize;
            let any = self.fallback.clone();
            let mut views: Vec<&wgpu::TextureView> = vec![&any.view; n];
            for (s, t, _) in st.slots.values() { views[*s as usize] = &t.view; }
            let g = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("perf48 texture array"),
                layout: &bx.layout,
                entries: &crate::samp176::group(&[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureViewArray(&views) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ]),
            });
            drop(views);
            st.group = Some(g);
            st.dirty = false;
            st.last_build = st.frames;
            for v in st.slots.values_mut() { v.2 = true; }
            st.rebuilds += 1;
            st.rebuild_us += t0.elapsed().as_micros();
            if let Ok(mut g) = RB50.lock() { *g = Some((std::time::Instant::now(), st.slots.len(), st.rebuilds)); } // qa50 log-only
        }
        if st.frames % 600 == 0 {
            log::info!("perf48 bindless: {} slots used (next {}), {} rebuilds avg {:.0} us, {} fallback frames, {} late runs (old pipeline until the next rebuild), {} group sets (qa50) at frame {}", st.slots.len(), st.next, st.rebuilds, st.rebuild_us as f64 / st.rebuilds.max(1) as f64, st.fallbacks, st.late_draws, st.gsets, st.frames);
        }
        st.late_draws += ids.iter().filter(|&&i| i == u32::MAX).count() as u64;
        st.gsets += (0..ids.len()).filter(|&i| ids[i] != u32::MAX && (i == 0 || ids[i - 1] == u32::MAX)).count() as u64; // qa50
        let group = st.group.clone()?;
        drop(st);
        // perf48 BLMDI: spans of consecutive bindless runs with the same pipeline + pool block -> one
        // multi_draw_indexed_indirect (pair id in first_instance); same draws, same order.
        let items: Vec<(bool, Run47)> = solid.iter().map(|r| (false, *r)).chain(layers.iter().map(|r| (true, *r))).collect();
        let pkey = |t: usize| { let (layer, r) = items[t]; if layer { visible[r.1].draws[r.2].kind as usize } else { r.0.0 } };
        let mdi = perf48_blmdi_on();
        let mut spans: Vec<(usize, usize, u32)> = Vec::with_capacity(items.len());
        let mut args: Vec<u32> = Vec::new();
        let mut t = 0;
        while t < items.len() {
            let mut e = t + 1;
            if mdi && ids[t] != u32::MAX {
                let (layer, r) = items[t];
                let (b, k) = (visible[r.1].block, pkey(t));
                while e < items.len() && ids[e] != u32::MAX && items[e].0 == layer && pkey(e) == k && visible[items[e].1.1].block == b { e += 1; }
            }
            let off = (args.len() / 5) as u32;
            if e - t > 1 {
                for x in t..e { let r = items[x].1; args.extend_from_slice(&[r.4, 1, r.3, visible[r.1].base_vertex as u32, ids[x]]); }
            }
            spans.push((t, e, off));
            t = e;
        }
        let mut mguard = bx.mdi.lock().ok()?;
        if !args.is_empty() {
            let need = (args.len() * 4) as u64;
            if mguard.as_ref().is_none_or(|(_, cap)| *cap < need) {
                let cap = need.next_power_of_two().max(64 * 1024);
                *mguard = Some((self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("perf48 world mdi"), size: cap, usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }), cap));
            }
            if let Some((b, _)) = mguard.as_ref() { self.queue.write_buffer(b, 0, bytemuck::cast_slice(&args)); }
        }
        let ibuf = if args.is_empty() { None } else { mguard.as_ref().map(|(b, _)| b.clone()) };
        drop(mguard);
        let mut calls = 0;
        let mut cur_pipe: Option<(bool, usize, bool)> = None;
        let mut group_set = false;
        let mut inst_set = false;
        let mut block = usize::MAX;
        let (mut otex, mut onrm) = (usize::MAX, usize::MAX);
        for (t, e, off) in spans {
            let (layer, ((p, _, _), mi, di, first, count)) = items[t];
            let id = ids[t];
            let m = visible[mi];
            let d = &m.draws[di];
            let old = id == u32::MAX; // Night layer or texture not in the group yet
            let pk = if layer { d.kind as usize } else { p };
            if cur_pipe != Some((layer, pk, old)) {
                pass.set_pipeline(if old && !layer {
                    if p == 0 { &self.pipes.opaque } else { &self.pipes.cutout }
                } else if old {
                    match d.kind {
                        DrawKind::Decal1 => &self.pipes.decal1,
                        DrawKind::Decal2 => &self.pipes.decal2,
                        DrawKind::Decal0 => &self.pipes.decal0,
                        DrawKind::Terrain0 => &self.pipes.terrain0,
                        DrawKind::Night => &self.pipes.night,
                        _ => &self.pipes.terrain,
                    }
                } else if !layer {
                    if p == 0 { &bx.opaque } else { &bx.cutout }
                } else {
                    match d.kind {
                        DrawKind::Decal1 => &bx.decal1,
                        DrawKind::Decal2 => &bx.decal2,
                        DrawKind::Decal0 => &bx.decal0,
                        DrawKind::Terrain0 => &bx.terrain0,
                        _ => &bx.terrain,
                    }
                });
                cur_pipe = Some((layer, pk, old));
            }
            if block != m.block {
                pass.set_vertex_buffer(0, m.vertex.slice(..));
                pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                block = m.block;
                cmd_add(0, 1);
            }
            if old {
                group_set = false;
                let (tp, np) = (Arc::as_ptr(&d.texture) as usize, Arc::as_ptr(&d.normal) as usize);
                if otex != tp { pass.set_bind_group(1, &d.texture.bind_group, &[]); otex = tp; cmd_add(1, 1); }
                if onrm != np { pass.set_bind_group(2, &d.normal.bind_group, &[]); onrm = np; cmd_add(2, 1); }
                pass.draw_indexed(first..first + count, m.base_vertex, 0..1);
            } else {
                if !group_set {
                    if !inst_set { pass.set_vertex_buffer(1, bx.pairs_buf.slice(..)); inst_set = true; }
                    pass.set_bind_group(1, &group, &[]);
                    group_set = true;
                    otex = usize::MAX;
                    onrm = usize::MAX;
                    cmd_add(1, 1);
                }
                match (&ibuf, e - t) {
                    (Some(b), n) if n > 1 => pass.multi_draw_indexed_indirect(b, off as u64 * 20, n as u32),
                    _ => pass.draw_indexed(first..first + count, m.base_vertex, id..id + 1),
                }
            }
            calls += 1;
            cmd_add(3, 1);
        }
        Some(calls)
    }
}
