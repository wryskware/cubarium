//! **RF-LIFE: what the plant pass draws under `FEED_LIFE`** (plan §2.4). After an expansion,
//! [`LifeFeed::record_draw`] fills the per-slot planes the plant pass reads beside
//! [`LifeOut`]'s cells (each slot's tip from its instance's wind fields, its `t0`, its candle
//! curve's gain and its captured fade starts) and the indirect draw's instance count (the
//! expansion's total, copied on the GPU). The render core draws it
//! ([`super::render_core::RenderCore::set_life_draw`]).

use anyhow::Result;
use bytemuck::{Pod, Zeroable};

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
    pub _pad: [u32; 3],
}

/// **What the plant pass draws under `FEED_LIFE`**, from one [`LifeFeed::record_draw`]:
/// - `out`: the expansion ([`LifeOut`]: cells, keys, previous keys, the colour table);
/// - `slots`: four planes of `out.slot_cap` f32s: each slot's tip (voxels, signed, as
///   `plants::tips_into`'s), its `t0`, its candle curve's gain and its captured fade starts'
///   first row plus one (bits). The tips plane comes first: a pass that reads tips by plant
///   (the fine models) binds this buffer as them, the slot standing for the plant;
/// - `params`: the plant pass's `LifeDrawParams` uniform;
/// - `args`: the indirect draw (36 vertices, one instance a cell, every cell the expansion
///   wrote);
/// - `clock`: the frame clock the cells' times count on (the plant pass's `t.x`), and
///   `grow_s`, how long a cell takes to arrive or leave (its `t.y`).
#[derive(Clone, Debug)]
pub struct LifeDraw {
    pub out: LifeOut,
    pub slots: wgpu::Buffer,
    pub params: wgpu::Buffer,
    pub args: wgpu::Buffer,
    pub clock: f32,
    pub grow_s: f32,
}

/// [`LifeFeed::record_draw`]'s buffers and pipeline, made on first use.
pub(super) struct DrawState {
    planes: wgpu::Buffer,
    cap: u32,
    colour: wgpu::Buffer,
    wind: wgpu::Buffer,
    params: wgpu::Buffer,
    args: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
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
            cap: 0,
            colour: uniform(gpu, "life draw colour params", std::mem::size_of::<ColourParams>() as u64),
            wind: uniform(gpu, "life draw wind", std::mem::size_of::<WindUniform>() as u64),
            params: uniform(gpu, "life draw params", std::mem::size_of::<DrawParams>() as u64),
            args,
            pipeline,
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
        let width = self.dims.0;
        let d = self.draw.as_mut().expect("made above");
        if d.cap != out.slot_cap {
            d.cap = out.slot_cap;
            d.planes = storage(gpu, "life slot planes", u64::from(4 * d.cap.max(1)) * 4, wgpu::BufferUsages::empty());
        }
        let params = DrawParams {
            base: out.row_base,
            rows: colour.rows,
            keys: colour.keys,
            fade: colour.fade,
            slot_cap: out.slot_cap,
            _pad: [0; 3],
        };
        let mut staging = Staging::default();
        staging.put(bytemuck::bytes_of(&colour), &d.colour);
        staging.put(bytemuck::bytes_of(&WindUniform::of(wind, width)), &d.wind);
        staging.put(bytemuck::bytes_of(&params), &d.params);
        staging.record(gpu, encoder)?;
        encoder.copy_buffer_to_buffer(&out.offsets, u64::from(out.slots) * 4, &d.args, 4, 4);
        if out.slots > 0 {
            let group = bind(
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
        Ok(LifeDraw {
            out,
            slots: d.planes.clone(),
            params: d.params.clone(),
            args: d.args.clone(),
            clock,
            grow_s: self.timing.grow_s.max(0.0),
        })
    }
}
