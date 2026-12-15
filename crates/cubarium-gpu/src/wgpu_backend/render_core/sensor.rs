//! **SENSOR: the drone's sensor view** (`design/handoffs/drone-sensor-view-2026-12-14.md`).
//! In the drone camera, where plants hide an animal, a tight patch round it is drawn in the
//! plan view's cyber look (the ground behind the plants, the animal shaded, the plants as faded
//! outlines), as if the drone had switched to another sensor there. An ordinary game draws the
//! hidden unit a second time in an x-ray style; here there is no second draw: the animal passes
//! already rasterise every animal fragment a plant hides before they drop it
//! (`rcore_life.wgsl`'s `lifeFigureHidden`), and with the sensor on they keep the chosen
//! animals' nearest fragments in a record first (`rcore_sensor_record.wgsl`). The sensor's
//! passes then draw the patches over the frame's colour after the life and water passes, before
//! the temporal resolve, FSR and the upscale (`rcore_sensor.wgsl`, with the plan view's own
//! look, `rcore_plan.wgsl`'s `planInk`). [`SensorStyle`] holds the look's numbers. The patch's
//! edge breaks into the cyber look's own scanlines, and it eases in and out by the same rows
//! (Wrysk's Scan, card 20261214-z6gb9).
//!
//! **Stage 2, the cost.** 60 pictures a second on the RTX 3070 is a requirement, so the sensor
//! draws only the spots, never a second whole frame, and nothing extra while no animal is
//! hidden:
//! - **Rects.** Each frame the CPU projects each chosen animal's posed bounds (`life.rs`'s
//!   `sensor_boxes`: its cubes' and any fine model's cells boxed by bone, as the tile masks'
//!   are; SENSOR-RECT, which replaced the figure spheres, 5x to 8x too wide), on the lap of the
//!   wrapped world it is nearest the eye on (SENSOR-TRIM-2: its far copies, small near the
//!   horizon, have no patch; [`plan_slots`]), grows the box by the patch's furthest reach,
//!   aligns it to the distance's cells and merges rects that overlap (each animal's patch must
//!   lie in one rect: the distance is found within a rect). The
//!   record, the ground's snapshot, the frame's colour the composite reads, and the distance's
//!   cells live in two buffers at those rects alone ([`SensorTargets`]), sized to need and kept
//!   (they grow by a quarter when outgrown, and go only when the sensor is off or the picture
//!   changes). Every pass is dispatched over the rects' 8 x 8 tiles alone. A chosen animal off
//!   screen has no rect.
//! - **Nothing while nothing is hidden.** No chosen animal on screen: no pass, no clear, and
//!   the animal passes find no rect (one load each). Chosen animals in sight, none hidden: the
//!   head's counters cleared (a few hundred bytes), the record's box and count atomics, and two
//!   single-workgroup passes (`sensorArm`, `sensorBoxes`) that leave every other pass's
//!   indirect arguments at zero. Last frame's boxes arm this frame (an animal just hidden shows
//!   from the next frame, under its ease).
//! - **Easing.** Each slot's ease (on the GPU, kept across frames) steps toward 1 while its
//!   animal is hidden and toward 0 while it is not, over [`SensorStyle::ease_s`] of the frame
//!   clock ([`SensorLook::dt`]); the patch is drawn at that share. An animal keeps its slot
//!   while it stays chosen; a slot taking another animal, or coming back on screen, starts at 0.
//! - **SENSOR-TRIM.** The tiled passes read the head's words from workgroup memory (loaded once
//!   a workgroup, not an atomic load each read) and add the composite's counts up a workgroup
//!   at a time; the animal passes widen a slot's box only where a fragment widens it (all of an
//!   animal's fragments otherwise queue on its four words). The core stamps round the
//!   sensor's passes (laps `sensor_arm`, `sensor_field`, `sensor_composite`).
//! - **The temporal resolves.** The composite marks its pixels in the record; FSR takes them as
//!   reactive and the game's own resolve takes their sample alone while the camera or the life
//!   clock moves (`rcore_sensor_mark.wgsl`), so the patch, which is drawn over the plants'
//!   depth, leaves no trail.
//!
//! **SENSOR-LOOKS: two looks for Wrysk to choose, each a switch at today's look.**
//! [`SensorStyle::palette`] (look question 5): the composite's last step maps the patch's
//! colour to a tone of the player's one colour by its luminance (`rcore_sensor.wgsl`'s
//! `sensorPalette`; the cyber palette leaves it as it is). [`SensorStyle::through_ground`]
//! (look question 3): what an ordinary game does with a second, depth-reversed draw of the
//! target, the animal passes already have, since they rasterise every fragment of an animal
//! and drop the hidden ones themselves; so the record keeps a chosen animal's fragments the
//! terrain hides as it keeps those the plants hide, for the slots the head's `GROUND` word
//! names (each chosen animal not under terrain: the CPU's [`SensorAnimals::roofed_where`]).
//! With the switch off that word is 0 and the terrain-hidden fragments are dropped as before.
//!
//! Off (the default) allocates nothing, records nothing and adds no pass; the animal passes
//! and the resolves then bind a 16-byte placeholder in the record's place and the frames are
//! today's.
use super::layer_b::Need;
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

/// The sensor view's own numbers (the app's `[sensor]` section sets them).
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
    /// How long a patch takes to ease in when its animal is hidden, and out when it is seen
    /// again, seconds of the frame clock (the handoff: nothing pops).
    pub ease_s: f32,
    /// SENSOR-LOOKS (look question 5, Wrysk's to choose): the patch's colours.
    pub palette: SensorPalette,
    /// The player's one colour, linear RGB (the drone screen's ink, #42C5F8 by default), for
    /// [`SensorPalette::Player`].
    pub player: [f32; 3],
    /// SENSOR-LOOKS (look question 3, Wrysk's to choose): a chosen animal's fragments that
    /// terrain (rock, ground) hides are recorded as the plants' are, so the patch shows it
    /// behind a rise or a boulder too; never while terrain stands over its head
    /// ([`SensorAnimals::roofed`]: caves are their own item). Off by default (plants only).
    pub through_ground: bool,
}

/// [`SensorStyle::ease_s`]'s default, seconds.
pub const EASE_S: f32 = 0.25;

/// The drone screen's ink, #42C5F8 (`game/ui/drone_screen.gd`), linear.
pub const PLAYER_INK: [f32; 3] = [0.054480, 0.558340, 0.938686];

impl SensorStyle {
    pub const DEFAULT: Self = Self {
        reach: 0.25, reach_least_px: 6.0, band: 0.3, plant_outline: 0.4, animal_fill: 3.0, ease_s: EASE_S,
        palette: SensorPalette::Cyber, player: PLAYER_INK, through_ground: false,
    };
}

/// The patch's colours (look question 5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SensorPalette {
    /// The cyber look's own (the plan view's solid treatment; organisms in their own
    /// material colours): today's (the default).
    #[default]
    Cyber,
    /// The player's one colour ([`SensorStyle::player`]): everything in the patch (ground,
    /// plant outlines, animals) a tone of it, by the cyber look's luminance, from black up to
    /// the colour itself, as a monochrome sensor feed.
    Player,
}

impl Default for SensorStyle {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Which animals the sensor looks for: up to [`SLOTS`] by sim id (`FigureInstance::id`, the
/// fauna id). None by default. Each keeps its slot while it stays in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorAnimals {
    ids: [u64; SLOTS],
    len: u8,
    /// Bit `k`: terrain stands over the head of `ids[k]` ([`Self::roofed_where`]).
    roofed: u32,
}

impl SensorAnimals {
    pub const NONE: Self = Self { ids: [0; SLOTS], len: 0, roofed: 0 };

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

    /// These animals, those for which `roofed` says terrain stands over their head marked so
    /// (underground or under an overhang: [`SensorStyle::through_ground`] leaves them out).
    pub fn roofed_where(mut self, roofed: impl Fn(u64) -> bool) -> Self {
        self.roofed = self.ids().iter().enumerate().filter(|(_, id)| roofed(**id)).fold(0, |m, (k, _)| m | 1 << k);
        self
    }

    /// Whether terrain stands over animal `id`'s head (as [`Self::roofed_where`] marked it).
    pub fn roofed(&self, id: u64) -> bool {
        self.ids().iter().position(|&a| a == id).is_some_and(|k| self.roofed >> k & 1 != 0)
    }
}

impl Default for SensorAnimals {
    fn default() -> Self {
        Self::NONE
    }
}

/// The sensor view's switch, its animals and its look: the plan view's solid treatment as
/// configured (`[plan.solid]`, its volumetric shading included), its own numbers, and the frame clock's step since the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SensorLook {
    pub show: SensorShow,
    pub animals: SensorAnimals,
    pub style: PlanStyle,
    pub patch: SensorStyle,
    /// Seconds of the frame clock since the last frame, for the ease (infinite: each patch
    /// is at once wholly in or out, as stills and tests want; the app gives its frame's step).
    pub dt: f32,
}

impl SensorLook {
    pub const OFF: Self = Self {
        show: SensorShow::Off, animals: SensorAnimals::NONE,
        style: PlanTreatment::Solid.style(), patch: SensorStyle::DEFAULT, dt: f32::INFINITY,
    };

    pub fn on(self) -> bool {
        self.show != SensorShow::Off
    }

    /// The ease's step this frame (a share of the way in or out).
    fn step(self) -> f32 {
        if self.patch.ease_s > 0.0 && self.dt.is_finite() { (self.dt / self.patch.ease_s).max(0.0) } else { f32::INFINITY }
    }
}

impl Default for SensorLook {
    fn default() -> Self {
        Self::OFF
    }
}

/// Slots, chosen animals at most (16: the interim rule's count, `sink/gpu/hosted.rs`).
pub const SLOTS: usize = 16;
/// How much each figure sphere grows before it is projected for its animal's rect (times its
/// radius, plus voxels), where the animal's posed bounds are not known (LIVE, a skin whose
/// weights do not sum, a box reaching past the eye): room for a fine model drawn in its
/// cubes' place, whose fragments outside the rect would be lost.
pub const SPHERE_GROW: (f32, f32) = (1.25, 2.0);
/// Rects at most (each a chosen animal's, or several merged).
const MOST_RECTS: usize = 16;

// The record's layout, words (`rcore_sensor_layout.wgsl`, which says what each holds; the test
// `the_wgsl_layout_matches` checks the two agree).
const ARMED: usize = 0;
const ACTIVE: usize = 1;
const DRAWN: usize = 2;
const RECTS: usize = 3;
const PX_TILES: usize = 4;
const CELL_TILES: usize = 5;
const CELL: usize = 6;
const STEP: usize = 7;
const UNION: usize = 8;
const CAP_PX: usize = 12;
const CAP_CELLS: usize = 13;
const WANTED: usize = 14;
const GROUND: usize = 15;
const EASE: usize = 16;
const REACH: usize = 32;
const BOXES: usize = 48;
const HIDDEN_FRAGMENTS: usize = 112;
const HIDDEN_PIXELS: usize = 128;
const COUNT_PATCH: usize = 144;
const COUNT_HIDDEN: usize = 145;
const COUNT_VISIBLE: usize = 146;
const COUNT_UNCHOSEN: usize = 147;
const MAP: usize = 160;
const MAP_PAIRS: usize = 32;
const RECT: usize = 232;
const RECT_WORDS: usize = 8;
const PATCHES: usize = 360;
/// The record's words before its two planes.
pub const HEAD_WORDS: u64 = 512;
#[cfg(test)]
const TILE_ROW: u32 = 32768;
const _: () = assert!(WANTED < GROUND && GROUND < EASE && EASE + SLOTS <= REACH && REACH + SLOTS <= BOXES && BOXES + 4 * SLOTS <= HIDDEN_FRAGMENTS);
const _: () = assert!(HIDDEN_PIXELS + SLOTS <= COUNT_PATCH && COUNT_UNCHOSEN < MAP);
const _: () = assert!(MAP + 1 + 2 * MAP_PAIRS <= RECT && MAP_PAIRS == 2 * SLOTS);
const _: () = assert!(RECT + RECT_WORDS * MOST_RECTS <= PATCHES && PATCHES + 1 + 8 * SLOTS <= HEAD_WORDS as usize);

/// The distance's cell, pixels at 1080 lines (scaled with the picture, at least 1, at most 8:
/// the mask reads at most 64 pixels a cell), and its reach in cells (each scan reads 2R+1 = 63).
const CELL_PX: f32 = 4.0;
const REACH_CELLS: u32 = 31;
/// A rect's extra pixels round the patch's grown box (the CPU's projection against the GPU's).
const RECT_PAD_PX: u32 = 2;
/// The planes' least capacity, pixels, and how much an outgrown capacity adds.
const LEAST_PX: u64 = 64 * 64;
const GROW: f64 = 1.25;

/// The distance's cell, pixels, for a picture `height` rows tall.
pub fn cell_px(height: u32) -> u32 {
    ((CELL_PX * height as f32 / 1080.0).round() as u32).clamp(1, 8)
}

/// The record's bytes for `px` rect pixels (the head and two words a pixel).
pub fn record_bytes(px: u64) -> u64 {
    4 * (HEAD_WORDS + 2 * px)
}

/// The atlas's bytes for `px` rect pixels and `cells` rect cells (five words a pixel: three
/// of the ground's surface and two of the frame's colour; six a cell: three planes of two).
pub fn atlas_bytes(px: u64, cells: u64) -> u64 {
    4 * (5 * px + 6 * cells)
}

/// The composite's WGSL: the plan view's module, the record's layout, then `rcore_sensor.wgsl`.
pub fn source() -> String {
    format!("{}\n{}\n{}", super::plan_pass::SOURCE, LAYOUT, include_str!("../../../shaders/rcore_sensor.wgsl"))
}

/// The record's layout (`rcore_sensor_layout.wgsl`).
pub const LAYOUT: &str = include_str!("../../../shaders/rcore_sensor_layout.wgsl");
/// The temporal resolves' read of the composite's marks: the layout, then
/// `rcore_sensor_mark.wgsl` (composed before `temporal.wgsl` and `fsr_game.wgsl`).
pub const MARK: &str = concat!(include_str!("../../../shaders/rcore_sensor_layout.wgsl"), "\n",
    include_str!("../../../shaders/rcore_sensor_mark.wgsl"));

/// One chosen animal the last frame recorded: its sim id, its box (first and last pixel,
/// inclusive), its hidden fragments and hidden pixels, and its ease.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct SensorSlot {
    pub animal: u64,
    pub first: [u32; 2],
    pub last: [u32; 2],
    pub hidden_fragments: u32,
    pub hidden_pixels: u32,
    pub ease: f32,
    /// SENSOR-RECT: its patch's reach this frame (pixels; 0 none), the screen box the CPU gave
    /// it (first and last pixel, inclusive: the box its rect was grown from; `None` off screen
    /// or the whole picture), and whether its cubes and a fine model were among the frame's
    /// figures the passes record.
    pub reach: f32,
    pub planned: Option<[u32; 4]>,
    pub cubes: bool,
    pub fine: bool,
}

/// What the last frame's sensor view recorded and drew, and what it cost.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct SensorCounts {
    /// Pixels whose nearest chosen animal fragment the plants hide, and those it is visible at
    /// (counted by the composite: zero on a frame that drew no patch).
    pub hidden_pixels: u64,
    pub visible_pixels: u64,
    /// Pixels a patch covers (any share).
    pub patch_pixels: u64,
    /// Hidden fragments of animals not chosen inside the rects (dropped, not recorded).
    pub unchosen_hidden_fragments: u64,
    pub slots: Vec<SensorSlot>,
    /// The bytes the sensor holds while on.
    pub bytes: u64,
    /// The passes that did work this frame (the head's clear, the arm, the snapshot if armed,
    /// the boxes, and the mask, rows, columns and composite if drawn).
    pub dispatches: u32,
    /// The rects this frame, their pixels and cells (what the snapshot and composite, and the
    /// mask, rows and columns, are dispatched over).
    pub rects: u32,
    pub rect_pixels: u64,
    pub rect_cells: u64,
    /// The planes' capacity, pixels and cells.
    pub capacity_pixels: u64,
    pub capacity_cells: u64,
    /// Whether this frame was armed (the planes written) and drew patches.
    pub armed: bool,
    pub drawn: bool,
}

/// One rect this frame: screen pixels `x0..x1`, `y0..y1` (whole cells; `x1` and `y1` may pass
/// the picture's edge by less than a cell).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rect {
    pub at: [u32; 2],
    pub size: [u32; 2],
    /// The least slot among the animals it holds (rects past the capacity go, highest first).
    slot: usize,
}

/// The rects for this frame: each slot's screen box `boxes` grown by its patch's furthest
/// reach for `style` (the reach the GPU will find is at most this, since the projected box
/// holds the drawn silhouette) and [`RECT_PAD_PX`], clipped to the picture `size`, aligned to
/// cells of `cell` pixels; rects that meet merged; then the first that fit `most` pixels.
pub(super) fn plan_rects(boxes: &[Need], size: (u32, u32), cell: u32, style: SensorStyle, most: u64) -> Vec<Rect> {
    let (w, h) = size;
    let least = style.reach_least_px * h as f32 / 1080.0;
    let furthest = (REACH_CELLS.max(3) - 2) as f32 * cell as f32;
    let mut rects: Vec<([u32; 4], usize)> = boxes.iter().enumerate().filter_map(|(slot, need)| {
        let [x0, y0, x1, y1] = match *need {
            Need::None => return None,
            Need::Full => [0, 0, w, h],
            Need::Rect(r) => r,
        };
        let reach = (style.reach * (y1 - y0) as f32).max(least).min(furthest);
        let grow = (reach + 2.0 * cell as f32).ceil() as u32 + RECT_PAD_PX;
        let lo = [x0.saturating_sub(grow) / cell * cell, y0.saturating_sub(grow) / cell * cell];
        let hi = [(x1 + grow).min(w).div_ceil(cell) * cell, (y1 + grow).min(h).div_ceil(cell) * cell];
        (lo[0] < hi[0] && lo[1] < hi[1]).then_some(([lo[0], lo[1], hi[0], hi[1]], slot))
    }).collect();
    // Merge rects that overlap, until none do.
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let (a, b) = (rects[i].0, rects[j].0);
                if a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3] {
                    rects[i] = ([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])], rects[i].1.min(rects[j].1));
                    rects.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }
    rects.sort_by_key(|r| r.1);
    let mut total = 0u64;
    rects.into_iter().take(MOST_RECTS).filter_map(|([x0, y0, x1, y1], slot)| {
        let px = u64::from(x1 - x0) * u64::from(y1 - y0);
        (total + px <= most).then(|| {
            total += px;
            Rect { at: [x0, y0], size: [x1 - x0, y1 - y0], slot }
        })
    }).collect()
}

/// SENSOR-TRIM-2: each chosen animal's screen boxes this frame ([`super::life::Life::sensor_boxes`]).
/// `near` by slot: its box on the lap it is nearest the eye on (the copy the player sees as the
/// animal). `far`: (slot, box) on each other lap of the wrapped world it is drawn on, a copy
/// far off (near the horizon); these have no rect of their own.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SlotBoxes {
    pub near: Vec<Need>,
    pub far: Vec<(usize, [u32; 4])>,
}

/// The rects for `boxes` ([`plan_rects`] over the near boxes), and the boxes they were grown
/// from. A far copy whose box meets a rect would have its fragments recorded there and widen
/// its slot's box on the GPU past the CPU's (a wider reach than its rect holds), so its box
/// joins its slot's near box and the rects are planned again; the rest are left out (their
/// fragments fall outside every rect: not recorded, so that copy has no patch).
pub(super) fn plan_slots(boxes: &SlotBoxes, size: (u32, u32), cell: u32, style: SensorStyle, most: u64) -> (Vec<Rect>, Vec<Need>) {
    let mut near = boxes.near.clone();
    let mut far = boxes.far.clone();
    loop {
        let rects = plan_rects(&near, size, cell, style, most);
        let meets = |b: &[u32; 4]| rects.iter().any(|r|
            b[0] < r.at[0] + r.size[0] && r.at[0] <= b[2] && b[1] < r.at[1] + r.size[1] && r.at[1] <= b[3]);
        let before = far.len();
        far.retain(|&(slot, b)| {
            let pulled = slot < near.len() && meets(&b);
            if pulled { near[slot] = near[slot].union(Need::Rect(b)); }
            !pulled
        });
        if far.len() == before {
            return (rects, near);
        }
    }
}

/// This frame's plan on the CPU: the rects, their tiles, pixels and cells.
#[derive(Clone, Debug, Default)]
struct Plan {
    rects: Vec<Rect>,
    px: u64,
    cells: u64,
    px_tiles: u32,
    cell_tiles: u32,
}

pub(super) struct SensorPass {
    layout: wgpu::BindGroupLayout,
    /// `rcore_sensor.wgsl`'s passes.
    arm: wgpu::ComputePipeline,
    snapshot: wgpu::ComputePipeline,
    boxes: wgpu::ComputePipeline,
    mask: wgpu::ComputePipeline,
    rows: wgpu::ComputePipeline,
    columns: wgpu::ComputePipeline,
    composite: wgpu::ComputePipeline,
    style: wgpu::Buffer,
    params: wgpu::Buffer,
    /// The indirect arguments: the snapshot's (0), the cells' passes (3), the composite (6).
    args: wgpu::Buffer,
    args_group: wgpu::BindGroup,
    /// A 1 x 1 image in the place of the frame's colour a pass does not touch (read or written).
    blank: Image,
    targets: Option<SensorTargets>,
    /// Each slot's animal, kept while it stays chosen, and whether it had a rect last frame.
    slots: [Option<u64>; SLOTS],
    /// A slot whose animal is no longer chosen: the share of its ease left to run out before
    /// the slot is free (its patch eases out meanwhile, nothing pops).
    leaving: [Option<f32>; SLOTS],
    shown: [bool; SLOTS],
    /// Slots whose ease starts again at 0 this frame (taken by another animal, or back on screen).
    fresh: [bool; SLOTS],
    plan: Plan,
    /// SENSOR-RECT: this frame's boxes from the CPU, and each slot's figures among the
    /// passes' (1 its cubes, 2 a fine model), for the counts.
    planned: Vec<Need>,
    drawn_by: [u8; SLOTS],
    look: SensorLook,
}

/// The record and the atlas at their capacity, and the passes' groups over the core's targets.
struct SensorTargets {
    generation: u64,
    size: (u32, u32),
    cell: u32,
    cap_px: u64,
    cap_cells: u64,
    record: wgpu::Buffer,
    atlas: wgpu::Buffer,
    /// By water: the group that reads the frame's colour (0) and the one that writes it (1).
    groups: [[wgpu::BindGroup; 2]; 2],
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
            entry(13, storage_buffer(false), CS), entry(14, uniform(false), CS), entry(15, storage_buffer(false), CS),
        ]);
        let args_layout = layout(gpu, "drone sensor view arguments", &[entry(0, storage_buffer(false), CS)]);
        let pipe = |entry_point, args: bool| {
            let layouts = if args { vec![Some(&inputs), Some(&args_layout)] } else { vec![Some(&inputs)] };
            compute(gpu, "drone sensor view", &module, entry_point, &layouts, &[])
        };
        let buffer = |label, size| gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label), size, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        let args = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("drone sensor arguments"), size: 4 * 12,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT, mapped_at_creation: false,
        });
        let args_group = group(gpu, "drone sensor view arguments", &args_layout, &[(0, args.as_entire_binding())]);
        let blank = image(gpu, "drone sensor blank", (1, 1, 1), wgpu::TextureDimension::D2, F::Rgba16Float,
            U::TEXTURE_BINDING | U::STORAGE_BINDING);
        Self {
            arm: pipe("sensorArm", true), snapshot: pipe("sensorSnapshot", false), boxes: pipe("sensorBoxes", true),
            mask: pipe("sensorMask", false), rows: pipe("sensorRows", false), columns: pipe("sensorColumns", false),
            composite: pipe("sensor", false), layout: inputs,
            style: buffer("drone sensor style", 7 * 16), params: buffer("drone sensor option", 48),
            args, args_group, blank, targets: None, slots: [None; SLOTS], leaving: [None; SLOTS], shown: [false; SLOTS], fresh: [false; SLOTS],
            plan: Plan::default(), planned: Vec::new(), drawn_by: [0; SLOTS], look: SensorLook::OFF,
        }
    }

    /// Drop the record and the atlas (the sensor is off, or the core's targets went).
    pub fn release(&mut self) {
        self.targets = None;
        self.slots = [None; SLOTS];
        self.leaving = [None; SLOTS];
        self.shown = [false; SLOTS];
        self.plan = Plan::default();
    }

    /// The record the animal passes and the resolves read this frame (after [`Self::place`]).
    pub fn record(&self) -> Option<&wgpu::Buffer> {
        self.targets.as_ref().map(|t| &t.record)
    }

    /// Whether this frame has a rect (else no pass runs: [`Self::begin`], [`Self::field`] and
    /// [`Self::composite`] do nothing).
    pub fn any(&self) -> bool {
        !self.plan.rects.is_empty()
    }

    /// Each slot's animal this frame: the chosen keep their slots, the newly chosen take the
    /// free ones (their ease starts at 0), one no longer chosen keeps its slot until its patch
    /// has eased out; and the uniforms for `look`.
    pub fn prepare(&mut self, gpu: &Gpu, t: &Targets, look: SensorLook) -> [Option<u64>; SLOTS] {
        let ids = look.animals.ids();
        for (s, leaving) in self.slots.iter_mut().zip(&mut self.leaving) {
            match *s {
                Some(id) if ids.contains(&id) => *leaving = None,
                Some(_) => {
                    let left = leaving.unwrap_or(1.0) - look.step();
                    *leaving = (left > 0.0).then_some(left);
                    if leaving.is_none() { *s = None; }
                }
                None => *leaving = None,
            }
        }
        self.fresh = [false; SLOTS];
        for &id in ids {
            if !self.slots.contains(&Some(id)) && let Some(k) = self.slots.iter().position(Option::is_none) {
                self.slots[k] = Some(id);
                self.fresh[k] = true;
            }
        }
        self.look = look;
        let plan = PlanLook { amount: 1.0, treatment: PlanTreatment::Solid, style: look.style };
        gpu.queue.write_buffer(&self.style, 0, bytemuck::cast_slice(&super::plan_pass::style_block(plan)));
        let p = look.patch;
        let words: [u32; 12] = [
            u32::from(p.palette == SensorPalette::Player), cell_px(t.size.1), REACH_CELLS, 0,
            p.reach.to_bits(), p.reach_least_px.to_bits(), p.band.to_bits(), p.plant_outline.to_bits(),
            p.animal_fill.to_bits(), p.player[0].to_bits(), p.player[1].to_bits(), p.player[2].to_bits(),
        ];
        gpu.queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&words));
        self.slots
    }

    /// The most rect pixels the planes may hold: the picture, or less where the device's
    /// largest storage binding is smaller.
    fn most_px(gpu: &Gpu, size: (u32, u32), cell: u32) -> u64 {
        let limit = u64::from(gpu.device.limits().max_storage_buffer_binding_size);
        let per_cell = 6.0 / f64::from(cell * cell);
        let by_atlas = (limit as f64 / 4.0 / (5.0 + per_cell)) as u64;
        let by_record = (limit / 4).saturating_sub(HEAD_WORDS) / 2;
        let picture = u64::from(size.0.div_ceil(cell) * cell) * u64::from(size.1.div_ceil(cell) * cell);
        picture.min(by_atlas).min(by_record)
    }

    /// This frame's rects from each slot's screen box `boxes` ([`super::life::Life::sensor_boxes`]),
    /// the record and the atlas fitted to them (grown, never shrunk), and the head the GPU reads
    /// written: the rects, the chosen figures `pairs` ((figure number, slot), the animal passes'
    /// numbering), the ease's step and capacities. A slot's ease starts again at 0 when it took
    /// another animal or came back on screen (cleared in `encoder`, after a grown record took
    /// the old one's eases).
    pub fn place(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, t: &Targets, camera: &wgpu::Buffer,
        boxes: &SlotBoxes, pairs: &[[u32; 2]], drawn_by: [u8; SLOTS]) {
        self.drawn_by = drawn_by;
        let cell = cell_px(t.size.1);
        let (rects, boxes) = plan_slots(boxes, t.size, cell, self.look.patch, Self::most_px(gpu, t.size, cell));
        self.planned = boxes.clone();
        let mut plan = Plan { rects, ..Plan::default() };
        let mut table = vec![0u32; 1 + 2 * MAP_PAIRS + (RECT - MAP - 1 - 2 * MAP_PAIRS) + RECT_WORDS * MOST_RECTS];
        let mut union = [u32::MAX, u32::MAX, 0, 0];
        for (k, r) in plan.rects.iter().enumerate() {
            let cells = [r.size[0] / cell, r.size[1] / cell];
            let row = &mut table[RECT - MAP + RECT_WORDS * k..RECT - MAP + RECT_WORDS * (k + 1)];
            row.copy_from_slice(&[r.at[0], r.at[1], r.size[0], r.size[1], plan.px as u32, plan.cells as u32, plan.px_tiles, plan.cell_tiles]);
            plan.px += u64::from(r.size[0]) * u64::from(r.size[1]);
            plan.cells += u64::from(cells[0]) * u64::from(cells[1]);
            plan.px_tiles += r.size[0].div_ceil(8) * r.size[1].div_ceil(8);
            plan.cell_tiles += cells[0].div_ceil(8) * cells[1].div_ceil(8);
            union = [union[0].min(r.at[0]), union[1].min(r.at[1]), union[2].max(r.at[0] + r.size[0]), union[3].max(r.at[1] + r.size[1])];
        }
        if plan.rects.is_empty() { union = [0; 4]; }
        let pairs = &pairs[..pairs.len().min(MAP_PAIRS)];
        table[0] = pairs.len() as u32;
        table[1..1 + 2 * pairs.len()].copy_from_slice(bytemuck::cast_slice(pairs));
        // Each slot with a rect now and none last frame starts its ease again.
        let mut on = [false; SLOTS];
        for (slot, b) in boxes.iter().enumerate().take(SLOTS) {
            on[slot] = *b != Need::None && plan.rects.iter().any(|r| {
                let Need::Rect([x0, y0, x1, y1]) = *b else { return true };
                x0 < r.at[0] + r.size[0] && r.at[0] < x1 && y0 < r.at[1] + r.size[1] && r.at[1] < y1
            });
            if on[slot] && !self.shown[slot] { self.fresh[slot] = true; }
        }
        self.shown = on;
        // Fit the record and the atlas: anew for another picture, grown when outgrown.
        let stale = self.targets.as_ref().is_none_or(|s| s.generation != t.generation || s.size != t.size || s.cell != cell);
        let outgrown = self.targets.as_ref().is_some_and(|s| s.cap_px < plan.px || s.cap_cells < plan.cells);
        if stale || outgrown {
            let grown = |need: u64, had: u64| if need <= had { had } else { ((need as f64 * GROW).ceil() as u64).max(LEAST_PX) };
            let (had_px, had_cells) = self.targets.as_ref().filter(|_| !stale).map_or((0, 0), |s| (s.cap_px, s.cap_cells));
            let most = Self::most_px(gpu, t.size, cell);
            let cap_px = grown(plan.px, had_px).min(most).max(plan.px);
            let cap_cells = grown(plan.cells, had_cells).max(plan.cells);
            let targets = self.make(gpu, t, camera, cell, cap_px, cap_cells);
            if let Some(old) = self.targets.as_ref().filter(|_| !stale) {
                // The kept state: last frame's activity and each slot's ease.
                encoder.copy_buffer_to_buffer(&old.record, 4 * ACTIVE as u64, &targets.record, 4 * ACTIVE as u64, 4);
                encoder.copy_buffer_to_buffer(&old.record, 4 * EASE as u64, &targets.record, 4 * EASE as u64, 4 * SLOTS as u64);
            }
            self.targets = Some(targets);
        }
        let s = self.targets.as_ref().unwrap();
        for (k, _) in self.fresh.iter().enumerate().filter(|(_, f)| **f) {
            encoder.clear_buffer(&s.record, 4 * (EASE + k) as u64, Some(4));
        }
        let mut words = [0u32; GROUND + 1 - RECTS];
        words[RECTS - RECTS] = plan.rects.len() as u32;
        words[PX_TILES - RECTS] = plan.px_tiles;
        words[CELL_TILES - RECTS] = plan.cell_tiles;
        words[CELL - RECTS] = cell;
        words[STEP - RECTS] = self.look.step().to_bits();
        words[UNION - RECTS..UNION + 4 - RECTS].copy_from_slice(&union);
        words[CAP_PX - RECTS] = s.cap_px as u32;
        words[CAP_CELLS - RECTS] = s.cap_cells as u32;
        words[WANTED - RECTS] = (0..SLOTS).filter(|&k| self.slots[k].is_some() && self.leaving[k].is_none()).fold(0, |m, k| m | 1 << k);
        // SENSOR-LOOKS: the slots whose terrain-hidden fragments the animal passes record
        // (none while `through_ground` is off: today's record, fragment for fragment).
        words[GROUND - RECTS] = if self.look.patch.through_ground {
            (0..SLOTS).filter(|&k| self.slots[k].is_some_and(|id| !self.look.animals.roofed(id)) && self.leaving[k].is_none())
                .fold(0, |m, k| m | 1 << k)
        } else { 0 };
        gpu.queue.write_buffer(&s.record, 4 * RECTS as u64, bytemuck::cast_slice(&words));
        gpu.queue.write_buffer(&s.record, 4 * MAP as u64, bytemuck::cast_slice(&table));
        if plan.rects.is_empty() {
            // No pass runs: nothing armed, active or drawn (the next frame with a rect starts unarmed).
            gpu.queue.write_buffer(&s.record, 4 * ARMED as u64, bytemuck::cast_slice(&[0u32; DRAWN + 1 - ARMED]));
        }
        self.plan = plan;
    }

    fn make(&self, gpu: &Gpu, t: &Targets, camera: &wgpu::Buffer, cell: u32, cap_px: u64, cap_cells: u64) -> SensorTargets {
        let record = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("drone sensor record"), size: record_bytes(cap_px),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let atlas = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("drone sensor atlas"), size: atlas_bytes(cap_px, cap_cells).max(16),
            usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false,
        });
        let groups = [false, true].map(|water| [false, true].map(|write| {
            let frame = &t.final_colour(water).view;
            group(gpu, "drone sensor view inputs", &self.layout, &[
                (0, self.style.as_entire_binding()), (1, camera.as_entire_binding()),
                (2, R::TextureView(&t.surface.view)), (3, R::TextureView(&t.water.view)),
                (4, R::TextureView(if write { &self.blank.view } else { frame })),
                (5, R::TextureView(if write { frame } else { &self.blank.view })),
                (13, record.as_entire_binding()), (14, self.params.as_entire_binding()), (15, atlas.as_entire_binding()),
            ])
        }));
        SensorTargets { generation: t.generation, size: t.size, cell, cap_px, cap_cells, record, atlas, groups }
    }

    /// Before the life passes, with the terrain's surface drawn: the head's counters cleared,
    /// the frame armed or not (last frame's boxes), and on an armed frame the planes cleared and
    /// the terrain's surface kept. Nothing without a rect.
    pub fn begin(&self, encoder: &mut wgpu::CommandEncoder, water: bool) {
        let Some(s) = self.targets.as_ref().filter(|_| self.any()) else { return };
        encoder.clear_buffer(&s.record, 4 * BOXES as u64, Some(4 * (COUNT_UNCHOSEN + 1 - BOXES) as u64));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("drone sensor arm"), timestamp_writes: None });
            pass.set_pipeline(&self.arm);
            pass.set_bind_group(0, &s.groups[usize::from(water)][0], &[]);
            pass.set_bind_group(1, &self.args_group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("drone sensor snapshot"), timestamp_writes: None });
        pass.set_pipeline(&self.snapshot);
        pass.set_bind_group(0, &s.groups[usize::from(water)][0], &[]);
        pass.dispatch_workgroups_indirect(&self.args, 0);
    }

    /// After the life and water passes: the boxes and eases, then (if drawn) the mask and the
    /// distance (`water`: the colour the water wrote). [`Self::composite`] follows (the core
    /// stamps between them).
    pub fn field(&self, encoder: &mut wgpu::CommandEncoder, water: bool) {
        let Some(s) = self.targets.as_ref().filter(|_| self.any()) else { return };
        let read = &s.groups[usize::from(water)][0];
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("drone sensor boxes"), timestamp_writes: None });
            pass.set_pipeline(&self.boxes);
            pass.set_bind_group(0, read, &[]);
            pass.set_bind_group(1, &self.args_group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("drone sensor field"), timestamp_writes: None });
        pass.set_bind_group(0, read, &[]);
        for pipe in [&self.mask, &self.rows, &self.columns] {
            pass.set_pipeline(pipe);
            pass.dispatch_workgroups_indirect(&self.args, 12);
        }
    }

    /// After [`Self::field`]: (if drawn) the composite over the frame's colour.
    pub fn composite(&self, encoder: &mut wgpu::CommandEncoder, water: bool) {
        let Some(s) = self.targets.as_ref().filter(|_| self.any()) else { return };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("drone sensor view"), timestamp_writes: None });
        pass.set_bind_group(0, &s.groups[usize::from(water)][1], &[]);
        pass.set_pipeline(&self.composite);
        pass.dispatch_workgroups_indirect(&self.args, 24);
    }

    /// The bytes held (the record, the atlas, the arguments, the uniforms and the blank).
    pub fn bytes(&self) -> u64 {
        let fixed = 4 * 12 + 7 * 16 + 48 + 8;
        self.targets.as_ref().map_or(0, |s| s.record.size() + s.atlas.size() + fixed)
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
        let any = self.any();
        // No rect, no pass: the head's counters are an earlier frame's, and this frame counted nothing.
        let mut n = if any { counts_of(&words, &self.slots) } else { SensorCounts::default() };
        n.armed &= any;
        n.drawn &= any;
        n.bytes = self.bytes();
        n.dispatches = if any { 3 + u32::from(n.armed) + 4 * u32::from(n.drawn) } else { 0 };
        n.rects = self.plan.rects.len() as u32;
        n.rect_pixels = self.plan.px;
        n.rect_cells = self.plan.cells;
        n.capacity_pixels = s.cap_px;
        n.capacity_cells = s.cap_cells;
        for slot in &mut n.slots {
            let Some(k) = self.slots.iter().position(|a| *a == Some(slot.animal)) else { continue };
            slot.planned = match self.planned.get(k) {
                Some(&Need::Rect([x0, y0, x1, y1])) => Some([x0, y0, x1 - 1, y1 - 1]),
                _ => None,
            };
            slot.cubes = self.drawn_by[k] & 1 != 0;
            slot.fine = self.drawn_by[k] & 2 != 0;
        }
        Ok(n)
    }
}

/// The counts in a record's head `words`, its slots' animals `slots` (those with a fragment).
fn counts_of(words: &[u32], slots: &[Option<u64>]) -> SensorCounts {
    let slots = slots.iter().enumerate().filter_map(|(k, a)| a.map(|a| (k, a)))
        .filter(|&(k, _)| words[BOXES + 4 * k + 2] != 0).map(|(k, animal)| {
        let b = &words[BOXES + 4 * k..BOXES + 4 * k + 4];
        SensorSlot {
            animal,
            first: [65535 - b[0], 65535 - b[1]],
            last: [b[2].saturating_sub(1), b[3].saturating_sub(1)],
            hidden_fragments: words[HIDDEN_FRAGMENTS + k],
            hidden_pixels: words[HIDDEN_PIXELS + k],
            ease: f32::from_bits(words[EASE + k]),
            reach: f32::from_bits(words[REACH + k]),
            ..SensorSlot::default()
        }
    }).collect();
    SensorCounts {
        hidden_pixels: u64::from(words[COUNT_HIDDEN]),
        visible_pixels: u64::from(words[COUNT_VISIBLE]),
        patch_pixels: u64::from(words[COUNT_PATCH]),
        unchosen_hidden_fragments: u64::from(words[COUNT_UNCHOSEN]),
        slots,
        armed: words[ARMED] != 0,
        drawn: words[DRAWN] != 0,
        ..SensorCounts::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The record's layout in `rcore_sensor_layout.wgsl` is this file's.
    #[test]
    fn the_wgsl_layout_matches() {
        let want: &[(&str, usize)] = &[
            ("SENSOR_SLOTS", SLOTS), ("SENSOR_ARMED", ARMED), ("SENSOR_ACTIVE", ACTIVE), ("SENSOR_DRAWN", DRAWN),
            ("SENSOR_RECTS", RECTS), ("SENSOR_PX_TILES", PX_TILES), ("SENSOR_CELL_TILES", CELL_TILES), ("SENSOR_CELL", CELL),
            ("SENSOR_STEP", STEP), ("SENSOR_UNION", UNION), ("SENSOR_CAP_PX", CAP_PX), ("SENSOR_CAP_CELLS", CAP_CELLS), ("SENSOR_WANTED", WANTED), ("SENSOR_GROUND", GROUND),
            ("SENSOR_EASE", EASE), ("SENSOR_REACH", REACH), ("SENSOR_BOXES", BOXES), ("SENSOR_HIDDEN_FRAGMENTS", HIDDEN_FRAGMENTS),
            ("SENSOR_HIDDEN_PIXELS", HIDDEN_PIXELS), ("SENSOR_COUNT_PATCH", COUNT_PATCH), ("SENSOR_COUNT_HIDDEN", COUNT_HIDDEN),
            ("SENSOR_COUNT_VISIBLE", COUNT_VISIBLE), ("SENSOR_COUNT_UNCHOSEN", COUNT_UNCHOSEN), ("SENSOR_MAP", MAP),
            ("SENSOR_MAP_PAIRS", MAP_PAIRS), ("SENSOR_RECT", RECT), ("SENSOR_RECT_WORDS", RECT_WORDS),
            ("SENSOR_MOST_RECTS", MOST_RECTS), ("SENSOR_PATCHES", PATCHES), ("SENSOR_HEAD", HEAD_WORDS as usize),
            ("SENSOR_TILE_ROW", TILE_ROW as usize),
        ];
        for (name, value) in want {
            let line = LAYOUT.lines().find(|l| l.starts_with(&format!("const {name} = "))).unwrap_or_else(|| panic!("{name} missing"));
            let got: usize = line.trim_start_matches(&format!("const {name} = ")).trim_end_matches("u;").parse().expect(line);
            assert_eq!(got, *value, "{name}");
        }
    }

    const STYLE: SensorStyle = SensorStyle::DEFAULT;

    /// A box 40 px tall at 1080 lines: reach 10 px, grown by 10 + two 4 px cells + 2 = 20 px,
    /// then out to whole cells; one off screen has no rect.
    #[test]
    fn a_rect_is_the_box_grown_by_the_reach_in_whole_cells() {
        let rects = plan_rects(&[Need::Rect([101, 203, 131, 243]), Need::None], (1920, 1080), 4, STYLE, u64::MAX);
        assert_eq!(rects, vec![Rect { at: [80, 180], size: [72, 84], slot: 0 }]);
    }

    /// Two boxes whose grown rects meet are one rect; one far off is its own. A rect at the
    /// picture's edge stops at it (to the whole cell).
    #[test]
    fn rects_that_meet_merge_and_stop_at_the_edge() {
        let boxes = [Need::Rect([100, 100, 140, 140]), Need::Rect([150, 100, 190, 140]), Need::Rect([1900, 1060, 1918, 1079])];
        let rects = plan_rects(&boxes, (1918, 1079), 4, STYLE, u64::MAX);
        assert_eq!(rects.len(), 2, "{rects:?}");
        assert_eq!(rects[0].at, [80, 80]);
        assert_eq!(rects[0].size, [212 - 80, 160 - 80]);
        assert_eq!(rects[1].at[0] + rects[1].size[0], 1920, "{rects:?}");
        assert_eq!(rects[1].at[1] + rects[1].size[1], 1080, "{rects:?}");
    }

    /// Past the capacity the rects of the later slots go first.
    #[test]
    fn rects_past_the_capacity_go_last_slot_first() {
        let boxes = [Need::Rect([1000, 100, 1040, 140]), Need::Rect([100, 100, 140, 140])];
        let one = plan_rects(&boxes, (1920, 1080), 4, STYLE, u64::MAX)[0].size;
        let rects = plan_rects(&boxes, (1920, 1080), 4, STYLE, u64::from(one[0] * one[1]) + 10);
        assert_eq!(rects.len(), 1);
        assert_eq!(rects[0].slot, 0);
    }

    /// SENSOR-TRIM-2 (the fixture's animal 95 at 1080 lines, `which/capture.log`): an animal
    /// drawn on four laps of the wrapped world, one near and three far off near the horizon,
    /// has one rect round its near copy alone (its box grown by the reach, 14.5 px, plus two
    /// cells and the pad: 25 px, to whole cells), not one box across the picture; the far
    /// copies are outside it and its planned box is the near one.
    #[test]
    fn an_animal_on_several_laps_has_a_rect_round_its_near_copy_alone() {
        let near = [899, 333, 980, 391];
        let far = [[951, 37, 964, 47], [1504, 26, 1516, 34], [401, 26, 412, 34]];
        let boxes = SlotBoxes { near: vec![Need::Rect(near)], far: far.iter().map(|&b| (0, b)).collect() };
        let (rects, planned) = plan_slots(&boxes, (1920, 1080), 4, STYLE, u64::MAX);
        assert_eq!(planned, vec![Need::Rect(near)]);
        assert_eq!(rects, vec![Rect { at: [872, 308], size: [1008 - 872, 416 - 308], slot: 0 }]);
        let r = rects[0];
        for b in far {
            let apart = b[2] < r.at[0] || r.at[0] + r.size[0] <= b[0] || b[3] < r.at[1] || r.at[1] + r.size[1] <= b[1];
            assert!(apart, "far copy {b:?} inside {r:?}");
        }
    }

    /// A far copy whose box meets another animal's rect would be recorded there (and widen its
    /// animal's box on the GPU), so it joins its animal's box and the rects hold both; a far
    /// copy that meets no rect stays out.
    #[test]
    fn a_far_copy_inside_a_rect_joins_its_animals_box() {
        let boxes = SlotBoxes {
            near: vec![Need::Rect([100, 100, 140, 140]), Need::Rect([1000, 600, 1040, 640])],
            far: vec![(1, [110, 110, 116, 116]), (1, [1500, 20, 1506, 26])],
        };
        let (rects, planned) = plan_slots(&boxes, (1920, 1080), 4, STYLE, u64::MAX);
        assert_eq!(planned, vec![Need::Rect([100, 100, 140, 140]), Need::Rect([110, 110, 1040, 640])]);
        let inside = |b: [u32; 4]| rects.iter().any(|r|
            r.at[0] <= b[0] && b[2] <= r.at[0] + r.size[0] && r.at[1] <= b[1] && b[3] <= r.at[1] + r.size[1]);
        assert!(inside([1000, 600, 1040, 640]) && inside([110, 110, 116, 116]), "{rects:?}");
        assert!(!rects.iter().any(|r| r.at[1] < 26 && 1500 < r.at[0] + r.size[0]), "{rects:?}");
    }

    /// The nearest lap is the copy nearest the eye in the wrapped world (512 wide): a point at
    /// x 500 seen from x 10 is nearest on lap -1 (x -12), not lap 0 (x 500); with z wrapping
    /// too, on its z lap as well.
    #[test]
    fn the_nearest_lap_is_the_copy_nearest_the_eye() {
        let nearest = super::super::life::nearest_lap;
        let laps = [(-1, 0), (0, 0), (1, 0), (-1, 1), (0, 1)];
        assert_eq!(nearest(&laps, [500.0, 30.0, 20.0], [10.0, 80.0, 20.0], (512.0, 512.0), false), Some((-1, 0)));
        assert_eq!(nearest(&laps, [100.0, 30.0, 20.0], [90.0, 80.0, 20.0], (512.0, 512.0), false), Some((0, 0)));
        assert_eq!(nearest(&laps, [1124.0, 30.0, 20.0], [90.0, 80.0, 530.0], (512.0, 512.0), true), Some((0, 1)));
        assert_eq!(nearest(&[], [0.0; 3], [0.0; 3], (512.0, 512.0), true), None);
    }
}
