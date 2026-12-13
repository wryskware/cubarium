//! **RF-LIFE: what the plant pass draws under `FEED_LIFE`** (plan §2.4). After an expansion,
//! [`LifeFeed::record_draw`] fills the per-slot planes the plant pass reads beside
//! [`LifeOut`]'s cells (each slot's tip from its instance's wind fields, its `t0`, its candle
//! curve's gain and its captured fade starts) and the indirect draw's instance count (the
//! expansion's total, copied on the GPU). The render core draws it
//! ([`super::render_core::RenderCore::set_life_draw`]).

use anyhow::Result;
use bytemuck::{Pod, Zeroable};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU32, Ordering};

use super::{ColourParams, Gpu, LifeFeed, LifeOut, Staging, WG, bind, grid, storage, uniform};
use crate::plants::Breeze;

/// The breeze the plants sway in this frame: today's [`Breeze`] at `seconds` (the clock
/// `plants::tips_into` is given) with `rain` (drizzle, shower, downpour) falling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LifeWind {
    pub breeze: Breeze,
    pub seconds: f64,
    pub rain: [f32; 3],
}

/// `life_colour.wgsl`'s `Wind`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct WindUniform {
    width: f32,
    env_now: f32,
    flutter_now: f32,
    peak_now: f32,
    period: f32,
    rise: f32,
    hold: f32,
    fall: f32,
    flutter: f32,
    flutter_s: f32,
    peak_vary: f32,
    peak_s: f32,
    sweeps: f32,
    waves: f32,
    rain: f32,
    on: u32,
}

// Leave ample exponent range for the shader's phase products and divisions.
// Outside this range we make no claim about displacement.
const WIND_LIMIT: f32 = (1 << 24) as f32;

// Cloned feeds can share their instance buffer. Nonnegative f32 values
// (including infinity for an unknown bound) are ordered by their bits.
#[derive(Clone, Default)]
pub(super) struct MaxWind(Arc<AtomicU32>);

impl MaxWind {
    pub(super) fn include(&self, wind: [f32; 3]) {
        let amp = if wind.into_iter().all(|v| v.abs() <= WIND_LIMIT) {
            wind[1].abs()
        } else {
            f32::INFINITY
        };
        if amp > self.get() {
            self.0.fetch_max(amp.to_bits(), Ordering::Relaxed);
        }
    }

    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

impl WindUniform {
    fn of(w: &LifeWind, width: u32) -> WindUniform {
        let b = &w.breeze;
        let on = b.period_s > 0.0 && w.seconds.is_finite();
        let turn = |period: f64| if period > 0.0 && on { (w.seconds / period).rem_euclid(1.0) as f32 } else { 0.0 };
        WindUniform {
            width: width as f32,
            env_now: if on { w.seconds.rem_euclid(b.period_s) as f32 } else { 0.0 },
            flutter_now: turn(b.flutter_s),
            peak_now: turn(b.peak_s),
            period: b.period_s as f32,
            rise: b.rise_s as f32,
            hold: b.hold_s as f32,
            fall: b.fall_s as f32,
            flutter: b.flutter as f32,
            flutter_s: b.flutter_s as f32,
            peak_vary: b.peak_vary as f32,
            peak_s: b.peak_s as f32,
            sweeps: b.sweeps as f32,
            waves: b.flutter_waves as f32,
            rain: (1.0 + b.shower_gain * f64::from(w.rain[1]) + b.storm_gain * f64::from(w.rain[2])) as f32,
            on: u32::from(on),
        }
    }

    // life_colour.wgsl: the Hermite envelope and both clamped-depth waves
    // are in [0, 1]. Use the uploaded rain gain, with room for f32 arithmetic,
    // sin and the height share's pow. Round outward to whole world voxels so
    // a changing rain intensity rarely invalidates a stationary camera.
    fn travel(&self, amplitude: f32) -> f32 {
        let phases = [self.env_now, self.flutter_now, self.peak_now, self.period, self.rise,
            self.hold, self.fall, self.flutter, self.flutter_s, self.peak_vary, self.peak_s,
            self.sweeps, self.waves, self.rain, amplitude];
        if !phases.into_iter().all(|v| v.abs() <= WIND_LIMIT)
            || [self.period, self.rise, self.fall, self.flutter_s, self.peak_s]
                .into_iter().any(|v| v > 0.0 && v < 1.0 / WIND_LIMIT)
            || (self.on != 0 && self.period <= 0.0)
        {
            return f32::INFINITY;
        }
        if self.on == 0 { return 0.0; }
        (amplitude * self.rain.max(0.0) * 1.01).ceil()
    }
}

// Draw handles and staged revisions can share the same plane. Never shrink
// its bound, even if a newer record is dropped before submission. Only the
// prefix written by the current draw is eligible for directional culling.
#[derive(Debug, Default)]
struct TipRange {
    slots: u32,
    travel: f32,
}

impl TipRange {
    fn include(&mut self, slots: u32, travel: f32) {
        self.slots = slots;
        self.travel = self.travel.max(travel);
    }

    fn bound(&self, slots: u32) -> Option<(u32, f32)> {
        (self.slots == slots && self.travel <= WIND_LIMIT).then_some((slots, self.travel))
    }
}

/// `rcore_plant_feed.wgsl`'s `LifeDrawParams`: the colour table's place in the rows buffer,
/// its rows, the keys it maps, the colour fade and the slot planes' stride.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct DrawParams {
    pub base: u32,
    pub rows: u32,
    pub keys: u32,
    pub fade: f32,
    pub slot_cap: u32,
    pub species_stride: u32,
    pub _pad: [u32; 2],
}

/// **What the plant pass draws under `FEED_LIFE`**, from one [`LifeFeed::record_draw`]:
/// - `out`: the expansion ([`LifeOut`]: cells, keys, previous keys, the colour table);
/// - `slots`: six planes of `out.slot_cap` words, starting with each slot's tip (voxels, signed, as
///   `plants::tips_into`'s), its `t0`, its candle curve's gain and its captured fade starts'
///   first row plus one (bits), then its range base and count-tree entry. Fine models
///   bind the first plane directly for their plant tips;
/// - `params`: the plant pass's `LifeDrawParams` uniform;
/// - `args`: the indirect draw (36 vertices, one instance a cell, every cell the expansion
///   wrote);
/// - `clock`: the frame clock the cells' times count on (the plant pass's `t.x`), and
///   `grow_s`, how long a cell takes to arrive or leave (its `t.y`).
#[derive(Clone, Debug)]
pub struct LifeDraw {
    pub out: LifeOut,
    pub(in crate::wgpu_backend) slots: wgpu::Buffer,
    tips: Arc<Mutex<TipRange>>,
    pub params: wgpu::Buffer,
    pub args: wgpu::Buffer,
    pub clock: f32,
    pub grow_s: f32,
    /// PLANT-MV: which of the feed's draws this is (one more each [`LifeFeed::record_draw`]), so
    /// the plant pass can tell whether the last picture drew the draw before it.
    pub serial: u64,
    /// PLANT-MV: the clock of the draw before this one, where `slots` holds a seventh plane,
    /// each slot's tip in that draw's breeze ([`LifeFeed::set_previous_tips`]); else `None`.
    pub previous: Option<f32>,
}

impl LifeDraw {
    pub(in crate::wgpu_backend) fn sway_bound(&self) -> Option<(u32, f32)> {
        self.tips.lock().ok()?.bound(self.out.slots)
    }

    #[cfg(test)]
    pub(in crate::wgpu_backend) fn write_tips(&self, gpu: &Gpu, tips: &[f32]) {
        assert_eq!(tips.len(), self.out.slots as usize);
        assert!(tips.iter().all(|t| t.is_finite()));
        let travel = tips.iter().fold(0.0_f32, |m, t| m.max(t.abs()));
        self.tips.lock().unwrap().include(self.out.slots, travel);
        gpu.queue.write_buffer(&self.slots, 0, bytemuck::cast_slice(tips));
    }

    /// PLANT-MV's test hook: last picture's tips, into the seventh plane (only where the draw
    /// has one, [`Self::previous`]).
    #[cfg(test)]
    pub(in crate::wgpu_backend) fn write_previous_tips(&self, gpu: &Gpu, tips: &[f32]) {
        assert!(self.previous.is_some(), "the draw has no previous tips' plane");
        assert_eq!(tips.len(), self.out.slots as usize);
        gpu.queue.write_buffer(&self.slots, 4 * 6 * u64::from(self.out.slot_cap), bytemuck::cast_slice(tips));
    }
}

/// [`LifeFeed::record_draw`]'s buffers and pipeline, made on first use.
#[derive(Clone)]
pub(super) struct DrawState {
    planes: wgpu::Buffer,
    tips: Arc<Mutex<TipRange>>,
    cap: u32,
    /// PLANT-MV: whether `planes` holds the seventh plane (last picture's tips).
    seven: bool,
    directory_revision: Option<u64>,
    colour: wgpu::Buffer,
    wind: wgpu::Buffer,
    params: wgpu::Buffer,
    args: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    /// PLANT-MV: last draw's breeze and clock, the draws so far, and the previous tips' pass
    /// and its breeze (made on first use).
    last: Option<(WindUniform, f32)>,
    serial: u64,
    previous: Option<(wgpu::ComputePipeline, wgpu::Buffer)>,
}

impl DrawState {
    fn new(gpu: &Gpu) -> Result<DrawState> {
        let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("life colour"),
            source: wgpu::ShaderSource::Wgsl(super::COLOUR_WGSL.into()),
        });
        let pipeline = crate::pipeline_cache::compute_pipeline(
            &gpu.device,
            &wgpu::ComputePipelineDescriptor {
                label: Some("slot_planes"),
                layout: None,
                module: &module,
                entry_point: Some("slot_planes"),
                compilation_options: Default::default(),
                cache: gpu.disk_pipeline_cache(),
            },
        );
        let args = super::filled(
            gpu,
            "life draw arguments",
            bytemuck::cast_slice(&[36u32, 0, 0, 0]),
            wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        )?;
        Ok(DrawState {
            planes: storage(gpu, "life slot planes", 16, wgpu::BufferUsages::empty()),
            tips: Default::default(),
            cap: 0,
            seven: false,
            directory_revision: None,
            colour: uniform(gpu, "life draw colour params", std::mem::size_of::<ColourParams>() as u64),
            wind: uniform(gpu, "life draw wind", std::mem::size_of::<WindUniform>() as u64),
            params: uniform(gpu, "life draw params", std::mem::size_of::<DrawParams>() as u64),
            args,
            pipeline,
            last: None,
            serial: 0,
            previous: None,
        })
    }

    /// PLANT-MV: the previous tips' pipeline and its breeze uniform.
    fn previous_pass(&mut self, gpu: &Gpu) -> &(wgpu::ComputePipeline, wgpu::Buffer) {
        self.previous.get_or_insert_with(|| {
            let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("life colour"),
                source: wgpu::ShaderSource::Wgsl(super::COLOUR_WGSL.into()),
            });
            let pipeline = crate::pipeline_cache::compute_pipeline(
                &gpu.device,
                &wgpu::ComputePipelineDescriptor {
                    label: Some("slot_prev_tips"),
                    layout: None,
                    module: &module,
                    entry_point: Some("slot_prev_tips"),
                    compilation_options: Default::default(),
                    cache: gpu.disk_pipeline_cache(),
                },
            );
            (pipeline, uniform(gpu, "life draw previous wind", std::mem::size_of::<WindUniform>() as u64))
        })
    }
}

impl LifeFeed {
    /// **What the plant pass draws** at frame-clock `clock` (seconds on the feed's clock, as
    /// the records' `t0`), with the plants swaying in `wind` and each candle curve's gain in
    /// `gains` (index 0 steady; [`LifeFeed::record_glow`]'s). Record after
    /// [`LifeFeed::record_expand`] each frame the plant pass draws.
    pub fn record_draw(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, clock: f32, wind: &LifeWind, gains: &[f32]) -> Result<LifeDraw> {
        if self.draw.is_none() {
            self.draw = Some(DrawState::new(gpu)?);
        }
        let colour = self.colour_params(clock, 0.0, gains);
        let out = self.out();
        let wind = WindUniform::of(wind, self.dims.0);
        let seven = self.previous_tips;
        let d = self.draw.as_mut().expect("made above");
        if d.cap != out.slot_cap || d.seven != seven {
            d.cap = out.slot_cap;
            d.seven = seven;
            d.tips = Default::default();
            d.directory_revision = None;
            let planes = if seven { 7 } else { 6 };
            d.planes = storage(gpu, "life slot planes", u64::from(planes * d.cap.max(1)) * 4, wgpu::BufferUsages::empty());
        }
        // PLANT-MV: the breeze and clock of the draw before this one (this draw's for the first).
        let (wind_prev, clock_prev) = d.last.unwrap_or((wind, clock));
        d.last = Some((wind, clock));
        d.serial += 1;
        let params = DrawParams {
            base: out.row_base,
            rows: colour.rows,
            keys: colour.keys,
            fade: colour.fade,
            slot_cap: out.slot_cap,
            // ModelKey's five kind classes, material, band, wilt and 24 state combinations.
            species_stride: 5 * self.keys.materials.max(1) * self.keys.bands.max(1) * self.keys.wilt_levels.max(1) * 24,
            _pad: [0; 2],
        };
        let mut staging = Staging::default();
        staging.put(bytemuck::bytes_of(&colour), &d.colour);
        staging.put(bytemuck::bytes_of(&wind), &d.wind);
        staging.put(bytemuck::bytes_of(&params), &d.params);
        if seven {
            let (_, prev) = d.previous_pass(gpu);
            staging.put(bytemuck::bytes_of(&wind_prev), prev);
        }
        staging.record(gpu, encoder)?;
        encoder.copy_buffer_to_buffer(&out.offsets, u64::from(out.slots) * 4, &d.args, 4, 4);
        if d.directory_revision != Some(out.revision) {
            let bytes = u64::from(d.cap) * 4;
            encoder.copy_buffer_to_buffer(&out.offsets, 0, &d.planes, 4 * bytes, bytes);
            encoder.copy_buffer_to_buffer(&out.offsets, 3 * bytes + 4, &d.planes, 5 * bytes, bytes);
            d.directory_revision = Some(out.revision);
        }
        if out.slots > 0 {
            let group = self.pass_groups.bind(
                gpu,
                &d.pipeline,
                "life slot planes",
                &[
                    (0, &d.colour),
                    (4, &self.instances),
                    (8, &self.offsets),
                    (11, &d.planes),
                    (12, &d.wind),
                ],
            );
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("life slot planes"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&d.pipeline);
            pass.set_bind_group(0, &group, &[]);
            let (x, y) = grid(out.slots, WG);
            pass.dispatch_workgroups(x, y, 1);
        }
        if seven && out.slots > 0 {
            let (pipeline, prev) = d.previous.as_ref().expect("made above");
            let group = self.pass_groups.bind(
                gpu,
                pipeline,
                "life previous tips",
                &[(0, &d.colour), (4, &self.instances), (11, &d.planes), (16, prev)],
            );
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("life previous tips"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            let (x, y) = grid(out.slots, WG);
            pass.dispatch_workgroups(x, y, 1);
        }
        d.tips.lock().unwrap().include(out.slots.min(out.slot_cap), wind.travel(self.max_wind.get()));
        Ok(LifeDraw {
            out,
            slots: d.planes.clone(),
            tips: d.tips.clone(),
            params: d.params.clone(),
            args: d.args.clone(),
            clock,
            grow_s: self.timing.grow_s.max(0.0),
            serial: d.serial,
            previous: seven.then_some(clock_prev),
        })
    }

    /// PLANT-MV: fill a seventh slot plane with each slot's tip in the previous draw's breeze
    /// from the next [`Self::record_draw`] on (`on`: while the FSR resolve takes the plants'
    /// motion); off, the planes are today's six.
    pub fn set_previous_tips(&mut self, on: bool) {
        self.previous_tips = on;
    }
}

#[test]
fn sway_bound_covers_signed_wind_rain_and_shared_plane_reuse() {
    let amp = MaxWind::default();
    let back = amp.clone();
    amp.include([0., 1., 0.]);
    back.include([4., -2., 0.25]);
    back.include([0.; 3]);
    assert_eq!(amp.get(), 2.);

    let mut wind = LifeWind { breeze: Breeze { period_s: 8., storm_gain: 3., ..Default::default() },
        seconds: 2., rain: [0.; 3] };
    let dry = WindUniform::of(&wind, 64).travel(amp.get());
    wind.rain[2] = 0.5;
    let wet = WindUniform::of(&wind, 64).travel(amp.get());
    assert!(dry >= 2. && dry < 5. && wet >= 5.);

    let mut plane = TipRange::default();
    plane.include(3, dry);
    let previous = plane.bound(3);
    plane.include(3, wet);
    assert_ne!(previous, plane.bound(3));
    plane.include(4, dry);
    assert_eq!(plane.bound(3), None, "a retained draw with stale slots");
    assert_eq!(plane.bound(4), Some((4, wet)), "a dropped dry record cannot narrow the plane");

    wind.breeze.period_s = 0.;
    assert_eq!(WindUniform::of(&wind, 64).travel(amp.get()), 0.);
    wind.breeze.period_s = 1e-30;
    assert!(!WindUniform::of(&wind, 64).travel(amp.get()).is_finite());
    amp.include([0., f32::NAN, 0.]);
    plane.include(4, WindUniform::of(&LifeWind { breeze: Breeze::default(), ..wind }, 64).travel(amp.get()));
    assert_eq!(plane.bound(4), None);
}

/// What the plant pass shades for one expanded cell ([`probe_shown_cells`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownCell {
    /// The cell the shade reads back from the visibility sample of this cell (`None`: the
    /// sample reads as empty).
    pub cell: Option<u32>,
    /// That cell's colour as it shows at the draw's clock, of its own part (wood for a trunk,
    /// heart for a heart, crown otherwise).
    pub colour: [f32; 3],
    /// Its row's emission (before its candle curve's gain).
    pub emit: [f32; 3],
}

const PROBE_WGSL: &str = r#"
const FEED_LIFE = true;

@group(0) @binding(0) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read> tips: array<f32>;
@group(0) @binding(2) var<storage, read> lifeKeys: array<u32>;
@group(0) @binding(3) var<storage, read> lifePrevKeys: array<u32>;
@group(0) @binding(4) var<storage, read> rows: array<Row>;
@group(0) @binding(5) var<storage, read> rowOf: array<u32>;
struct LifeDrawParams {
    base: u32,
    rows: u32,
    keys: u32,
    fade: f32,
    slot_cap: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}
@group(0) @binding(6) var<uniform> lifeDraw: LifeDrawParams;
struct Probe {
    first: u32,
    n: u32,
    now: f32,
    total: u32,
}
@group(0) @binding(7) var<uniform> probe: Probe;
@group(0) @binding(8) var<storage, read_write> shown: array<vec4<f32>>;

// Resolve a compact diagnostic ordinal through the same tip directory as the draw.
fn probeAddress(ordinal: u32) -> u32 {
    let cap = lifeDraw.slot_cap;
    var slot = 0u;
    var left = ordinal;
    for (var bit = cap; bit > 0u; bit >>= 1u) {
        let next = slot + bit;
        if (next <= cap) {
            let count = bitcast<u32>(tips[5u * cap + next - 1u]);
            if (count <= left) {
                slot = next;
                left -= count;
            }
        }
    }
    return bitcast<u32>(tips[4u * cap + slot]) + left;
}

@compute @workgroup_size(64)
fn probe_main(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let k = gid.x + gid.y * groups.x * 64u;
    if (k >= probe.n) { return; }
    let ordinal = probe.first + k;
    let i = probeAddress(ordinal);
    // The visibility pass's sample of cell i (texel bits 0: face 0's corner texel), read back
    // as the shade reads it.
    let s = plantIdPack(i + 1u, 0u, 1234.5);
    if (plantIdEmpty(s) || plantIdCell(s) == 0u) {
        shown[2u * k] = vec4(0.0, 0.0, 0.0, bitcast<f32>(0xFFFFFFFFu));
        shown[2u * k + 1u] = vec4(0.0);
        return;
    }
    let j = plantIdCell(s) - 1u;
    let c = cells[j];
    // `rcore_plant_feed.wgsl`'s lifeColours for cell j.
    let slot = c.y & 0x7FFFFu;
    let cap = lifeDraw.slot_cap;
    let t0 = tips[cap + slot];
    let fromAt = bitcast<u32>(tips[3u * cap + slot]);
    let view = RowView(lifeDraw.base, lifeDraw.rows, lifeDraw.keys, lifeDraw.fade);
    let row = shownRow(view, lifeKeys[j], lifePrevKeys[j], fromAt, t0, probe.now);
    let part = (c.w >> 24u) & 7u;
    var col = row.crown;
    if (part == 1u) { col = row.wood; }
    if (part == 3u) { col = row.heart; }
    shown[2u * k] = vec4(col.rgb, bitcast<f32>(select(0xFFFFFFFFu, ordinal, i == j)));
    shown[2u * k + 1u] = vec4(row.emit.rgb, 0.0);
}
"#;

/// **What the plant pass resolves for each of the first `cells` cells of `draw`** (a
/// diagnostic and the tests' probe, RF-W5-COLOUR): each cell's visibility sample packed and
/// read back by the plant pass's own words (`rcore_plant_id.wgsl`), then the cell that names
/// coloured through the colour table bound as the plant pass binds it (`life_rows.wgsl`'s
/// `shownRow` at the draw's clock). Waits for the device.
pub fn probe_shown_cells(gpu: &Gpu, draw: &LifeDraw, cells: u32) -> Result<Vec<ShownCell>> {
    let source = format!(
        "{}\n{}\n{}",
        include_str!("../../shaders/rcore_plant_id.wgsl"),
        include_str!("../../shaders/life_rows.wgsl"),
        PROBE_WGSL
    );
    let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("life shown probe"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = crate::pipeline_cache::compute_pipeline(
        &gpu.device,
        &wgpu::ComputePipelineDescriptor {
            label: Some("life shown probe"),
            layout: None,
            module: &module,
            entry_point: Some("probe_main"),
            compilation_options: Default::default(),
            cache: gpu.disk_pipeline_cache(),
        },
    );
    const CHUNK: u32 = 1 << 20;
    let out = storage(gpu, "life shown probe out", u64::from(CHUNK) * 32, wgpu::BufferUsages::empty());
    let params = crate::wgpu_backend::upload::buffer(gpu, "life shown probe params", 16, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
    let mut shown = Vec::with_capacity(cells as usize);
    let mut first = 0u32;
    while first < cells {
        let n = (cells - first).min(CHUNK);
        gpu.queue.write_buffer(&params, 0, bytemuck::cast_slice(&[first, n, draw.clock.to_bits(), 0]));
        let group = bind(
            gpu,
            &pipeline,
            "life shown probe",
            &[
                (0, &draw.out.cells),
                (1, &draw.slots),
                (2, &draw.out.keys),
                (3, &draw.out.prev_keys),
                (4, &draw.out.rows),
                (5, &draw.out.row_of),
                (6, &draw.params),
                (7, &params),
                (8, &out),
            ],
        );
        let mut encoder = gpu.encoder("life shown probe");
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("life shown probe"), timestamp_writes: None });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            let (x, y) = grid(n, WG);
            pass.dispatch_workgroups(x, y, 1);
        }
        gpu.queue.submit([encoder.finish()]);
        let words = super::read_words(gpu, &out, u64::from(n) * 32)?;
        for w in words.chunks_exact(8) {
            let f = |k: usize| f32::from_bits(w[k]);
            shown.push(ShownCell {
                cell: (w[3] != u32::MAX).then_some(w[3]),
                colour: [f(0), f(1), f(2)],
                emit: [f(4), f(5), f(6)],
            });
        }
        first += n;
    }
    Ok(shown)
}
