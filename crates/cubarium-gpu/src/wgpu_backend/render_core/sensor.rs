//! **SENSOR, stage 1: the drone's sensor view** (`design/handoffs/drone-sensor-view-2026-12-14.md`).
//! In the drone camera, where plants hide an animal, that spot of the picture is drawn in the
//! plan view's cyber look, as if the drone had switched to another sensor there. An ordinary
//! game draws the hidden unit a second time in an x-ray style; here there is no second draw:
//! the animal passes already rasterise every animal fragment a plant hides before they drop it
//! (`rcore_life.wgsl`'s `lifeFigureHidden`), and with the sensor on they keep each pixel's
//! nearest animal fragment in a record first (`rcore_sensor_record.wgsl`). One compute pass
//! after the life and water passes, before the temporal resolve or the upscale, draws the
//! option asked for over the frame's colour, so the frame's bloom and resolve apply to it
//! (`rcore_sensor.wgsl`, with the plan view's own look, `rcore_plan.wgsl`'s `planInk`).
//!
//! Wrysk picked option B (a patch with the plants as outlines) and asked for it tight, the
//! plants faded and the animal shaded (SENSOR-PROTO-3): the patch is the pixels within a reach
//! of the animal's silhouette, the ground round its feet included ([`SensorStyle`] holds the
//! numbers). How its edge meets the picture is still open: three edges ([`SensorEdge`]) for
//! Wrysk to pick from. Simply, still: full-frame record, copies and passes while on. Off (the
//! default) allocates nothing, records nothing and adds no pass; the animal passes then bind a
//! 16-byte placeholder in the record's place and the camera's frames are today's.
//!
//! Which animals ([`SensorAnimals`], SENSOR-PROTO-2): the plants hide only the chosen ones'
//! fragments from the record's point of view; every other animal's hidden fragments are dropped
//! as before. Visible fragments of every animal are kept, so a visible animal inside a patch
//! still shows. The chosen take the box slots in their order, on the CPU each frame
//! ([`SensorPass::write_map`]).
//!
//! Not in this stage: animals within a range of the camera, the drone mode's wiring in
//! the hosted renderer (`sink/gpu/hosted.rs`'s `present_free` sets the style, a note says where
//! the switch goes), easing, the patch's edge and colours (the plain feather and the plan
//! palette), rect-sized targets.
use super::plan::{PlanLook, PlanStyle, PlanTreatment};
use super::{CS, Gpu, Image, Targets, compute, entry, float2d, group, image, layout, sampled, storage, storage_buffer, uniform};
use anyhow::{Context, Result};
use wgpu::{BindingResource as R, TextureFormat as F, TextureUsages as U, TextureViewDimension as V};

/// Whether the sensor view shows, where plants hide an animal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SensorShow {
    /// Nothing: today's picture (the default).
    #[default]
    Off,
    /// Wrysk's B, tight: a patch hugging each hidden animal, where the picture is the cyber look
    /// of the ground behind the plants and of the animal (hidden and visible parts), the plants
    /// as faded outlines.
    Patch,
}

/// How the patch's outer band goes over to the normal picture (SENSOR-PROTO-3: three to show
/// Wrysk; the two not picked go).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SensorEdge {
    /// The cyber look fades into the normal picture.
    #[default]
    Fade,
    /// The fade, with a thin dark line at the band's inner edge and a faint glow line in the
    /// cyber blue on it.
    Rim,
    /// Whole rows of the cyber look give way to the normal picture across the band, more rows
    /// toward the outside, the rows fixed to the screen.
    Scan,
}

impl SensorEdge {
    fn code(self) -> u32 {
        match self {
            Self::Fade => 0,
            Self::Rim => 1,
            Self::Scan => 2,
        }
    }
}

/// The sensor view's own numbers (constants for now; a config section like `[plan.solid]` when
/// they settle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SensorStyle {
    /// How far the patch reaches from the animal's silhouette, as a share of its box's height
    /// on screen (Wrysk: "fairly tight"; a quarter).
    pub reach: f32,
    /// The least reach, pixels at 1080 lines (so a far animal still has ground round its feet).
    pub reach_least_px: f32,
    /// The edge band, as a share of the reach, at the patch's outside.
    pub band: f32,
    /// The plants' outlines, as a share of the plan look's full line (Wrysk: "fade the plants").
    pub plant_outline: f32,
    /// The animal's fill, times the solid treatment's (Wrysk: "shade the animal a bit").
    pub animal_fill: f32,
}

impl SensorStyle {
    pub const DEFAULT: Self = Self { reach: 0.25, reach_least_px: 6.0, band: 0.3, plant_outline: 0.4, animal_fill: 3.0 };
}

impl Default for SensorStyle {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Which animals the sensor looks for: up to [`SLOTS`] by sim id (`FigureInstance::id`, the
/// fauna id), each taking the box slot of its place in the list. None by default. (Room for a
/// choice by range of the camera later: another constructor filling the same list.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorAnimals {
    ids: [u64; SLOTS],
    len: u8,
}

impl SensorAnimals {
    pub const NONE: Self = Self { ids: [0; SLOTS], len: 0 };

    /// The animals `ids`, the first [`SLOTS`] of them (a repeat keeps its first place).
    pub fn of(ids: &[u64]) -> Self {
        let mut out = Self::NONE;
        for &id in ids {
            if usize::from(out.len) < SLOTS && !out.ids().contains(&id) {
                out.ids[usize::from(out.len)] = id;
                out.len += 1;
            }
        }
        out
    }

    pub fn ids(&self) -> &[u64] {
        &self.ids[..usize::from(self.len)]
    }
}

impl Default for SensorAnimals {
    fn default() -> Self {
        Self::NONE
    }
}

/// The sensor view's switch, its animals and its look: the plan view's solid treatment as
/// configured (`[plan.solid]`, its volumetric shading included), its own numbers and its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SensorLook {
    pub show: SensorShow,
    pub edge: SensorEdge,
    pub animals: SensorAnimals,
    pub style: PlanStyle,
    pub patch: SensorStyle,
}

impl SensorLook {
    pub const OFF: Self = Self {
        show: SensorShow::Off, edge: SensorEdge::Fade, animals: SensorAnimals::NONE,
        style: PlanTreatment::Solid.style(), patch: SensorStyle::DEFAULT,
    };

    pub fn on(self) -> bool {
        self.show != SensorShow::Off
    }
}

impl Default for SensorLook {
    fn default() -> Self {
        Self::OFF
    }
}

/// The record's words before its two per-pixel planes (`rcore_sensor_record.wgsl`).
pub const HEAD_WORDS: u64 = 1232;
/// Box slots in the record (63: a pixel's slot 63 is none).
pub const SLOTS: usize = 63;
const BOXES: usize = 64;
/// The chosen animals' figures this frame: a count, then (figure number, slot) pairs, two a
/// chosen animal at most (written by the CPU, not cleared).
const MAP: usize = 464;
const MAP_PAIRS: usize = 2 * SLOTS;
const _: () = assert!(MAP + 1 + 2 * MAP_PAIRS <= PATCHES);
/// This frame's patches (written by the composite's first pass): a count, then 8 words each.
const PATCHES: usize = 720;
const _: () = assert!(PATCHES + 1 + 8 * SLOTS <= HEAD_WORDS as usize);
/// The distance's cell, pixels at 1080 lines (scaled with the picture, at least 1, at most 8:
/// the mask reads at most 64 pixels a cell), and its reach in cells (each scan reads 2R+1 = 63).
const CELL_PX: f32 = 4.0;
const REACH_CELLS: u32 = 31;

/// The distance's cell, pixels, for a picture `height` rows tall.
pub fn cell_px(height: u32) -> u32 {
    ((CELL_PX * height as f32 / 1080.0).round() as u32).clamp(1, 8)
}
const HIDDEN_FRAGMENTS: usize = 320;
const HIDDEN_PIXELS: usize = 384;
const COUNT_PATCH: usize = 448;
const COUNT_HIDDEN: usize = 449;
const COUNT_VISIBLE: usize = 450;
const COUNT_UNCHOSEN: usize = 451;

/// The record's bytes for a picture of `size`.
pub fn record_bytes(size: (u32, u32)) -> u64 {
    4 * (HEAD_WORDS + 2 * u64::from(size.0) * u64::from(size.1))
}

/// The composite's WGSL: the plan view's module, then `rcore_sensor.wgsl`.
pub fn source() -> String {
    format!("{}\n{}", super::plan_pass::SOURCE, include_str!("../../../shaders/rcore_sensor.wgsl"))
}

/// One chosen animal the last frame recorded: its sim id, its box (first and last pixel,
/// inclusive), its hidden fragments and hidden pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct SensorSlot {
    pub animal: u64,
    pub first: [u32; 2],
    pub last: [u32; 2],
    pub hidden_fragments: u32,
    pub hidden_pixels: u32,
}

/// What the last frame's sensor view recorded and drew.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct SensorCounts {
    /// Pixels whose nearest animal fragment the plants hide, and those it is visible at.
    pub hidden_pixels: u64,
    pub visible_pixels: u64,
    /// Pixels a patch covers (any share).
    pub patch_pixels: u64,
    /// Hidden fragments of animals not chosen (dropped, not recorded).
    pub unchosen_hidden_fragments: u64,
    pub slots: Vec<SensorSlot>,
    /// The bytes the sensor holds while on, and the passes it adds a frame (clears and copies
    /// counted).
    pub bytes: u64,
    pub dispatches: u32,
}

pub(super) struct SensorPass {
    layout: wgpu::BindGroupLayout,
    cells_layout: wgpu::BindGroupLayout,
    /// The patches, the mask, the rows, the columns, the composite (`rcore_sensor.wgsl`).
    boxes: wgpu::ComputePipeline,
    mask: wgpu::ComputePipeline,
    rows: wgpu::ComputePipeline,
    columns: wgpu::ComputePipeline,
    pipeline: wgpu::ComputePipeline,
    style: wgpu::Buffer,
    params: wgpu::Buffer,
    targets: Option<SensorTargets>,
    /// The animals of the last [`Self::prepare`], in slot order.
    animals: SensorAnimals,
}

struct SensorTargets {
    generation: u64,
    size: (u32, u32),
    record: wgpu::Buffer,
    /// The surface as the terrain alone left it.
    ground: Image,
    /// The frame's colour before the pass.
    before: Image,
    /// The distance's cells: the mask, the rows' nearest, the distance (`rcore_sensor.wgsl`).
    cells: [Image; 3],
    groups: [wgpu::BindGroup; 2],
    /// Group 1 of the mask, rows, columns and composite passes (what each reads and writes).
    cell_groups: [wgpu::BindGroup; 4],
}

impl SensorPass {
    pub fn new(gpu: &Gpu) -> Self {
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("drone sensor view"), source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let inputs = layout(gpu, "drone sensor view inputs", &[
            entry(0, uniform(false), CS), entry(1, uniform(false), CS),
            entry(2, sampled(wgpu::TextureSampleType::Uint, V::D2), CS),
            entry(3, float2d(), CS), entry(4, float2d(), CS), entry(5, storage(F::Rgba16Float, V::D2), CS),
            entry(12, sampled(wgpu::TextureSampleType::Uint, V::D2), CS),
            entry(13, storage_buffer(false), CS), entry(14, uniform(false), CS),
        ]);
        let cells_layout = layout(gpu, "drone sensor view cells", &[
            entry(0, float2d(), CS), entry(1, storage(F::Rg32Float, V::D2), CS),
        ]);
        let pipe = |entry_point| compute(gpu, "drone sensor view", &module, entry_point, &[Some(&inputs), Some(&cells_layout)], &[]);
        let buffer = |label, size| gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label), size, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        Self {
            boxes: pipe("sensorBoxes"), mask: pipe("sensorMask"), rows: pipe("sensorRows"), columns: pipe("sensorColumns"),
            pipeline: pipe("sensor"), layout: inputs, cells_layout,
            style: buffer("drone sensor style", 7 * 16), params: buffer("drone sensor option", 48), targets: None, animals: SensorAnimals::NONE,
        }
    }

    /// Drop the record and copies (the sensor is off, or the core's targets went).
    pub fn release(&mut self) {
        self.targets = None;
    }

    /// The record the animal passes write this frame (after [`Self::prepare`]).
    pub fn record(&self) -> Option<&wgpu::Buffer> {
        self.targets.as_ref().map(|t| &t.record)
    }

    /// Fit the record and copies to the core's targets `t` and write the look's uniforms.
    pub fn prepare(&mut self, gpu: &Gpu, t: &Targets, camera: &wgpu::Buffer, look: SensorLook) {
        let cell = cell_px(t.size.1);
        if self.targets.as_ref().is_none_or(|s| s.generation != t.generation || s.size != t.size) {
            self.targets = None;
            let (w, h) = t.size;
            let record = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("drone sensor record"), size: record_bytes(t.size),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let ground = image(gpu, "drone sensor ground", (w, h, 1), wgpu::TextureDimension::D2,
                F::Rgba32Uint, U::TEXTURE_BINDING | U::COPY_DST);
            let before = image(gpu, "drone sensor colour before", (w, h, 1), wgpu::TextureDimension::D2,
                F::Rgba16Float, U::TEXTURE_BINDING | U::COPY_DST);
            let cells = ["drone sensor mask", "drone sensor rows", "drone sensor distance"].map(|label| image(gpu, label,
                (w.div_ceil(cell), h.div_ceil(cell), 1), wgpu::TextureDimension::D2, F::Rg32Float,
                U::TEXTURE_BINDING | U::STORAGE_BINDING));
            let groups = [false, true].map(|water| group(gpu, "drone sensor view inputs", &self.layout, &[
                (0, self.style.as_entire_binding()), (1, camera.as_entire_binding()),
                (2, R::TextureView(&t.surface.view)), (3, R::TextureView(&t.water.view)),
                (4, R::TextureView(&before.view)), (5, R::TextureView(&t.final_colour(water).view)),
                (12, R::TextureView(&ground.view)),
                (13, record.as_entire_binding()), (14, self.params.as_entire_binding()),
            ]));
            // (read, write): the mask reads the distance (unused), the rows the mask, the columns
            // the rows, the composite the distance (writing the mask, unused).
            let cell_groups = [(2, 0), (0, 1), (1, 2), (2, 0)].map(|(read, write): (usize, usize)| group(gpu, "drone sensor view cells", &self.cells_layout, &[
                (0, R::TextureView(&cells[read].view)), (1, R::TextureView(&cells[write].view)),
            ]));
            self.targets = Some(SensorTargets { generation: t.generation, size: t.size, record, ground, before, cells, groups, cell_groups });
        }
        self.animals = look.animals;
        let plan = PlanLook { amount: 1.0, treatment: PlanTreatment::Solid, style: look.style };
        gpu.queue.write_buffer(&self.style, 0, bytemuck::cast_slice(&super::plan_pass::style_block(plan)));
        let p = look.patch;
        let words: [u32; 12] = [
            look.edge.code(), cell, REACH_CELLS, 0,
            p.reach.to_bits(), p.reach_least_px.to_bits(), p.band.to_bits(), p.plant_outline.to_bits(),
            p.animal_fill.to_bits(), 0, 0, 0,
        ];
        gpu.queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&words));
    }

    /// Clear the record before the animal passes write it (all but the figure map, which
    /// [`Self::write_map`] writes on the queue, before this frame's commands run).
    pub fn begin(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(s) = &self.targets {
            encoder.clear_buffer(&s.record, 0, Some(4 * MAP as u64));
            encoder.clear_buffer(&s.record, 4 * HEAD_WORDS, None);
        }
    }

    /// This frame's chosen figures: `pairs` of (figure number in the animal passes' numbering,
    /// from 1; slot), at most [`MAP_PAIRS`] (the rest are not recorded as chosen).
    pub fn write_map(&self, gpu: &Gpu, pairs: &[[u32; 2]]) {
        if let Some(s) = &self.targets {
            let pairs = &pairs[..pairs.len().min(MAP_PAIRS)];
            let mut words = Vec::with_capacity(1 + 2 * pairs.len());
            words.push(pairs.len() as u32);
            words.extend(pairs.iter().flatten());
            gpu.queue.write_buffer(&s.record, 4 * MAP as u64, bytemuck::cast_slice(&words));
        }
    }

    /// The surface as the terrain alone left it, before the life passes draw into it.
    pub fn snapshot(&self, encoder: &mut wgpu::CommandEncoder, t: &Targets) {
        if let Some(s) = &self.targets {
            encoder.copy_texture_to_texture(t.surface.texture.as_image_copy(), s.ground.texture.as_image_copy(), s.ground.texture.size());
        }
    }

    /// Draw the patches over the frame's colour (`water`: the colour the water wrote): the
    /// patches listed, the distance from their animals in cells, then the composite.
    pub fn composite(&self, encoder: &mut wgpu::CommandEncoder, t: &Targets, water: bool) {
        let Some(s) = &self.targets else { return };
        encoder.copy_texture_to_texture(t.final_colour(water).texture.as_image_copy(), s.before.texture.as_image_copy(), s.before.texture.size());
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("drone sensor view"), timestamp_writes: None });
        pass.set_bind_group(0, &s.groups[usize::from(water)], &[]);
        pass.set_bind_group(1, &s.cell_groups[0], &[]);
        pass.set_pipeline(&self.boxes);
        pass.dispatch_workgroups(1, 1, 1);
        let cells = s.cells[0].texture.size();
        for (k, pipe) in [&self.mask, &self.rows, &self.columns].into_iter().enumerate() {
            pass.set_bind_group(1, &s.cell_groups[k], &[]);
            pass.set_pipeline(pipe);
            pass.dispatch_workgroups(cells.width.div_ceil(8), cells.height.div_ceil(8), 1);
        }
        pass.set_bind_group(1, &s.cell_groups[3], &[]);
        pass.set_pipeline(&self.pipeline);
        pass.dispatch_workgroups(s.size.0.div_ceil(8), s.size.1.div_ceil(8), 1);
    }

    /// The bytes held and the passes added a frame (the clear, the two copies, the five
    /// dispatches).
    pub fn cost(&self) -> (u64, u32) {
        self.targets.as_ref().map_or((0, 0), |s| {
            let (w, h) = (u64::from(s.size.0), u64::from(s.size.1));
            let c = s.cells[0].texture.size();
            let cells = 3 * 8 * u64::from(c.width) * u64::from(c.height);
            (s.record.size() + 16 * w * h + 8 * w * h + cells + 7 * 16 + 48, 8)
        })
    }

    /// The last frame's counts (waits on the device).
    pub fn read_counts(&self, gpu: &Gpu) -> Result<SensorCounts> {
        let s = self.targets.as_ref().context("the sensor view is off")?;
        let bytes = 4 * HEAD_WORDS;
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("drone sensor counts"), size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("drone sensor counts");
        encoder.copy_buffer_to_buffer(&s.record, 0, &read, 0, bytes);
        let submission = gpu.queue.submit([encoder.finish()]);
        let slice = read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(Some(submission), std::time::Duration::from_secs(10))?;
        let words: Vec<u32> = {
            let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("sensor counts readback: {e:?}"))?;
            bytes.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
        };
        read.unmap();
        let (bytes, dispatches) = self.cost();
        Ok(counts_of(&words, self.animals.ids(), bytes, dispatches))
    }
}

/// The counts in a record's head `words`, its slots the `animals` (those with a fragment).
fn counts_of(words: &[u32], animals: &[u64], bytes: u64, dispatches: u32) -> SensorCounts {
    let slots = animals.iter().enumerate().filter(|&(k, _)| words[BOXES + 4 * k + 2] != 0).map(|(k, &animal)| {
        let b = &words[BOXES + 4 * k..BOXES + 4 * k + 4];
        SensorSlot {
            animal,
            first: [65535 - b[0], 65535 - b[1]],
            last: [b[2].saturating_sub(1), b[3].saturating_sub(1)],
            hidden_fragments: words[HIDDEN_FRAGMENTS + k],
            hidden_pixels: words[HIDDEN_PIXELS + k],
        }
    }).collect();
    SensorCounts {
        hidden_pixels: u64::from(words[COUNT_HIDDEN]),
        visible_pixels: u64::from(words[COUNT_VISIBLE]),
        patch_pixels: u64::from(words[COUNT_PATCH]),
        unchosen_hidden_fragments: u64::from(words[COUNT_UNCHOSEN]),
        slots,
        bytes,
        dispatches,
    }
}
