//! Turning a [`FloraView`]'s stands into voxels the presenter can draw, with baked models
//! when supplied and procedural glyph palettes otherwise. The glowcap glyph's palette
//! is explicitly **interim** (see `GLOWCAP_INTERIM_CAP_SRGB`).
//!
//! # Why an occupancy grid and not a sprite list
//!
//! The presenter has no depth buffer: it paints slabs far to near and, inside a slab,
//! rows bottom to top, and that traversal *is* the depth test (see
//! [`crate::voxel::present`]). A stand drawn as one sprite at one moment of that
//! traversal would therefore be either wholly in front of or wholly behind everything in
//! the slabs it spans — and a crown is a **horizontal disc**, so it spans several of
//! them. The only placement that occludes correctly is the one the terrain already uses:
//! decompose the stand into voxels and let each voxel be drawn at the point where a solid
//! block at *its own* `(x, y, z)` would be drawn.
//!
//! So this module builds, once per frame, a sparse grid of
//! [`Part`] over the world's `(z, x, y)` — the same indexing the roof map uses — and the
//! presenter reads it per voxel inside its one traversal. Nearer terrain then hides a
//! trunk because the nearer slab paints later; the trunk hides farther terrain because
//! its own slab paints later than that one; and water in the trunk's own cell blends over
//! it because, within a cell, the plant is stamped before the water.
//!
//! # The procedural glyph geometry
//!
//! A stand on support `(x, y, z)` rises `H = round(crown_height(W))` voxels above the
//! support's top face: a **trunk** in cells `y + 1 ..= y + H − 1` of the support's own
//! column, and a **crown** disc of half-width `crown_radius(W)` voxels, in `x` and `z`,
//! centred on `y + H` — the cell the trunk's top would have been, because a crown grows
//! at the top of a stem and not above it. That disc is the same set of columns
//! `cubarium_voxel_flora`'s shade model calls crown cover, so what shades is what is
//! drawn. `x` wraps with the ring; `z` and `y` clip at the world's faces; a cell inside
//! solid terrain is dropped, so a stand whose support has been buried does not paint
//! inside rock.
//!
//! A site whose [`cubarium_voxel_flora::Ground`] shows a **seed mark** — a seed landed in
//! the last two minutes, or the bank is about to sprout ([`Ground::seed_mark`], package
//! SM) — is a single **sprout** cell just above its support. A bank that is only waiting
//! draws nothing. A site can hold a bank *and* a living stand, and the stand's own cells
//! outrank the sprout, so the mark shows only where the gap is open.
//!
//! [`Ground::seed_mark`]: cubarium_voxel_flora::Ground::seed_mark
//!
//! Whole voxels are the picture's own quantisation. The model's crown top is a float and
//! its disc a float radius; the drawing rounds both, so a stand's drawn top can sit half
//! a voxel from the height the shade model used. Pixel art has no finer answer at 4 px
//! per voxel.


use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FaceDraw, FaceLayer, FloraView, MAX_FOLIAGE_LAYERS, Site, Species, Stand};

use crate::present::{mix, srgb_linear};

use super::colours;
use super::model::{self, ModelCell, ModelLibrary, Tag};
use super::sparse::SparseGrid;
use super::vine;

// --- The five palettes ---------------------------------------------------------------
//
// All five live in the Outrun family of `design/appearance.md`, as the strata do — deep
// indigo and violet, electric blue-cyan, magenta, one warm accent — and the two originals
// are separated the way `art/PLANTS.md` separates the same two names: bloomcrown warm —
// violet wood under a magenta canopy with a warm bloom heart — and umbrellafrond cool —
// deep teal wood under a turquoise frond with a mint heart. Warm against cool is the
// one distinction that survives a 4-pixel-wide trunk.
//
// The three round-4 producers take the three remaining directions of that family, so that
// every crown is its own hue and no two of the five sit next to each other:
//
// - **springturf** electric blue — the producer cyan of the appearance doc, on an indigo
//   wood. A one-cell turf, so what has to read at a glance is the single bright pixel.
// - **stonecushion** pale stone-lilac — the only *low-chroma* palette of the five, which
//   is how a mineral crust reads beside four saturated plants. Its distinction is chroma
//   and value rather than hue, and that survives being one cell wide.
// - **velvetpad** deep violet — saturated indigo-violet with a periwinkle heart, the
//   understory floor under somebody else's canopy.
//
// `the_five_palettes_are_distinct_and_the_three_new_crowns_stamp_a_cell` in this module's
// tests keeps every pair apart in linear light.

/// Bloomcrown wood: a warm plum, clear of the soil violet it stands on.
pub const BLOOM_WOOD_SRGB: u32 = 0x0075_2A58;
/// Bloomcrown canopy at full foliage: the appearance doc's magenta.
pub const BLOOM_CROWN_SRGB: u32 = 0x00E0_4A96;
/// The bloom heart: the one warm accent, as the cube's art keeps it.
pub const BLOOM_HEART_SRGB: u32 = 0x00FF_A85C;

/// Umbrellafrond wood: deep teal, a hollow-dweller's stem.
pub const FROND_WOOD_SRGB: u32 = 0x0021_5A70;
/// Umbrellafrond canopy at full foliage: turquoise.
pub const FROND_CROWN_SRGB: u32 = 0x0033_D2AE;
/// The frond's centre: mint.
pub const FROND_HEART_SRGB: u32 = 0x00A6_F5DC;

/// Springturf wood: indigo, barely seen — a turf's crown sits straight on the ground, so
/// this shows only as the colour a shed crown falls back toward.
pub const TURF_WOOD_SRGB: u32 = 0x002E_4FB5;
/// Springturf canopy: the appearance doc's producer cyan, `#42C5F8`.
pub const TURF_CROWN_SRGB: u32 = 0x0042_C5F8;
/// Springturf's centre: pale ice.
pub const TURF_HEART_SRGB: u32 = 0x00BF_EBFF;

/// Stonecushion wood: grey-violet, the mineral end of the family.
pub const CUSHION_WOOD_SRGB: u32 = 0x0057_506E;
/// Stonecushion canopy: pale stone-lilac — the one low-chroma crown of the five.
pub const CUSHION_CROWN_SRGB: u32 = 0x00B9_A8D6;
/// Stonecushion's centre: near-white lilac.
pub const CUSHION_HEART_SRGB: u32 = 0x00EF_E6FF;

/// Velvetpad wood: deep indigo-violet.
pub const PAD_WOOD_SRGB: u32 = 0x002B_1B6B;
/// Velvetpad canopy: electric violet.
pub const PAD_CROWN_SRGB: u32 = 0x007B_5CF0;
/// Velvetpad's centre: periwinkle.
pub const PAD_HEART_SRGB: u32 = 0x00C3_B4FF;

// --- The glowcap's interim glyph -----------------------------------------------------
//
// **A placeholder, and named one.** The art direction of the voxel world is Wrysk's own
// thread (`design/handoffs/voxel-art-direction-handoff-2026-09-17.md`), which will produce
// `design/voxel-art-direction.md`; the agent-made consumer study at 68a8215 is **paused and
// not canon** and is deliberately not implemented here. Until that doc lands, a glowcap is
// one cell in one placeholder colour on the face above its support, and a small follow-up
// package replaces this with whatever the art direction specifies.
//
// The colour is chosen for one reason only — to be unmistakably *not* one of the five, so
// that a fungus in a screenshot is legible as a sixth thing. Acid yellow-green is the one
// direction of the Outrun family none of the five producers uses, and it is the farthest of
// the candidates measured from all five crowns in linear light (0.70 to umbrellafrond's
// turquoise, the nearest of them, against the five's own closest pair at 0.45):
// `the_interim_glowcap_glyph_is_one_cell_in_its_own_placeholder_colour` in this module's
// tests pins the distance and the single cell.

/// Glowcap mycelium: a dim olive. A one-cell stand has no trunk, so this shows only as the
/// colour a spent cap falls back toward. **Interim.**
pub const GLOWCAP_INTERIM_WOOD_SRGB: u32 = 0x004A_5A2E;
/// The glowcap's cap: acid yellow-green, the one hue none of the five producers holds.
/// **Interim** — a placeholder glyph colour, not an art-direction decision.
pub const GLOWCAP_INTERIM_CAP_SRGB: u32 = 0x00C8_F03C;
/// The cap's centre, which for a one-cell stand is the whole of it: pale bioluminescent
/// green. **Interim.**
pub const GLOWCAP_INTERIM_HEART_SRGB: u32 = 0x00EF_FFC0;

// --- Package N's three: interim glyph colours ----------------------------------------
//
// **Interim, and named so**, like the glowcap's. Taken straight from the body-plan hexes of
// `design/art-direction/species-dossiers-2026-09-21.md` D11–D13 (wood, main foliage, one
// accent each); no look is decided here, and the crown shape is the generic disc.

/// Vaulttree bark (D11 `#2A0E4A`). **Interim.**
pub const VAULT_INTERIM_WOOD_SRGB: u32 = 0x002A_0E4A;
/// Vaulttree lobes (D11 body `#2B6AD0`). **Interim.**
pub const VAULT_INTERIM_CROWN_SRGB: u32 = 0x002B_6AD0;
/// Vaulttree lobe rim (D11 `#42C5F8`). **Interim.**
pub const VAULT_INTERIM_HEART_SRGB: u32 = 0x0042_C5F8;
/// Lanternberry stems (D12 `#3A1A7A`). **Interim.**
pub const LANTERN_INTERIM_WOOD_SRGB: u32 = 0x003A_1A7A;
/// Lanternberry leaflets (D12 `#2B6AD0`). **Interim.**
pub const LANTERN_INTERIM_CROWN_SRGB: u32 = 0x002B_6AD0;
/// Lanternberry bell seam (D12 `#FF2AFC`). **Interim.**
pub const LANTERN_INTERIM_HEART_SRGB: u32 = 0x00FF_2AFC;
/// Siphonreed stem below the water line (D13 `#1E2798`). **Interim.**
pub const REED_INTERIM_WOOD_SRGB: u32 = 0x001E_2798;
/// Siphonreed stem above the water line (D13 `#2B6AD0`). **Interim.**
pub const REED_INTERIM_CROWN_SRGB: u32 = 0x002B_6AD0;
/// Siphonreed ripe tuft (D13 `#B99BE6`). **Interim.**
pub const REED_INTERIM_HEART_SRGB: u32 = 0x00B9_9BE6;

/// How far a crown with no foliage left falls back toward its own wood colour. Crown
/// fill is `P / (α·W)`, so a stand that has shed its canopy reads as bare structure
/// rather than as a full crown that happens to be dark.
pub const CROWN_BARE: f32 = 0.85;
/// The most a wilting stand desaturates toward its own luminance, at `μ = 0`. Bounded
/// well below 1 on purpose: a dry stand must still read as its species' warm or cool,
/// because the species is the thing the picture is for.
pub const WILT_DESAT: f32 = 0.5;
/// How far a wilting stand also darkens, at `μ = 0`.
pub const WILT_DARK: f32 = 0.25;
/// How far the crown's heart pixels lean toward the heart colour at full foliage.
pub const HEART_TINT: f32 = 0.75;

// --- Substrate & Dead organic matter palettes ----------------------------------------
pub const LOG_RIM_SRGB: u32 = 0x007A_4A6E;
pub const LOG_FRONT_SRGB: u32 = 0x004E_2846;
pub const LOG_DARK_SRGB: u32 = 0x003A_1C36;
pub const LOG_TOP_SRGB: u32 = 0x006E_3E62;

pub const LITTER_SRGB: u32 = 0x003D_1E38;
pub const LITTER_FLECKS_SRGB: u32 = 0x00A0_5580;

pub const CARRION_SRGB: u32 = 0x002A_1628;
pub const CARRION_BONE_SRGB: u32 = 0x008A_7C9A;

/// A fallen log's style: dark bark wood, flat wood top, cut-end belly.
pub fn log_style() -> Style {
    Style {
        wood: srgb_linear(LOG_FRONT_SRGB),
        crown: srgb_linear(LOG_TOP_SRGB),
        heart: srgb_linear(LOG_DARK_SRGB),
    }
}

/// Leaf litter detritus style.
pub fn litter_style() -> Style {
    Style {
        wood: srgb_linear(LITTER_SRGB),
        crown: srgb_linear(LITTER_FLECKS_SRGB),
        heart: srgb_linear(LITTER_SRGB),
    }
}

/// Carrion / skeletal remnants style.
pub fn carrion_style() -> Style {
    Style {
        wood: srgb_linear(CARRION_SRGB),
        crown: srgb_linear(CARRION_BONE_SRGB),
        heart: srgb_linear(CARRION_BONE_SRGB),
    }
}

/// **A glassfilm floor mark** (roster R2b): one per site holding film, on its support
/// face, drawn in [`colours::FILM_INTERIM`] at `strength`, the site's film over its
/// capacity (`film_capacity_per_m2 × cell area`, the plant layer's own), in `[0, 1]`. A
/// grazed trail shows as less tint; the drawn strength fades toward this on the frame
/// clock, so nothing pops.
pub use cubarium_session::view_state::{FilmMark, film_marks};

/// Drawn film strengths are quantized to this many levels, so every film mark shares a
/// handful of styles (the GPU renderer has 256 style slots for the whole scene). A
/// presentation constant, not an ecological number.
const FILM_LEVELS: f32 = 8.0;

/// The time constant a drawn film mark's strength eases toward its stock with, seconds
/// of frame clock: a grazed trail dims and a fresh patch brightens without a pop. A
/// presentation constant.
const FILM_FADE_S: f32 = 1.0;

/// The level, of [`FILM_LEVELS`], a film mark at a drawn strength is drawn at.
fn film_level(strength: f32) -> u8 {
    (strength.clamp(0.0, 1.0) * FILM_LEVELS).round() as u8
}

/// One rebuild's film easing: `drawn` (ascending by site) eased by `k` toward `marks`
/// (also ascending). A mark with film moves `k` of the way to its stock (all the way when
/// `k` is 1, the first rebuild); a drawn mark whose film is gone dims by `1 − k` and is
/// dropped once it is under half a level. One merge of the two lists.
fn ease_film(
    drawn: &[(cubarium_voxel_flora::Site, f32)],
    marks: &[FilmMark],
    k: f32,
) -> Vec<(cubarium_voxel_flora::Site, f32)> {
    let first = k >= 1.0;
    let mut next = Vec::with_capacity(marks.len() + drawn.len());
    let dim = |next: &mut Vec<_>, site, d: f32| {
        let d = d * (1.0 - k);
        if d * FILM_LEVELS >= 0.5 {
            next.push((site, d));
        }
    };
    let mut old = drawn.iter().peekable();
    for m in marks {
        while let Some(&&(site, d)) = old.peek() {
            if site >= m.site {
                break;
            }
            old.next();
            dim(&mut next, site, d);
        }
        let from = match old.peek() {
            Some(&&(site, d)) if site == m.site => {
                old.next();
                d
            }
            _ => 0.0,
        };
        let d = if first {
            m.strength
        } else {
            from + (m.strength - from) * k
        };
        next.push((m.site, d));
    }
    for &(site, d) in old {
        dim(&mut next, site, d);
    }
    next
}

/// A film mark's style at a drawn strength: [`colours::FILM_INTERIM`], washed and darkened
/// toward bare (the wilt treatment, [`wilted`]) as the strength falls — a grazed face shows
/// less tint. Interim, with the colour, until the art direction covers the film.
fn film_style(strength: f32) -> Style {
    let level = f32::from(film_level(strength)) / FILM_LEVELS;
    let c = wilted(srgb_linear(colours::FILM_INTERIM), 1.0 - level);
    Style {
        wood: c,
        crown: c,
        heart: c,
    }
}

/// What a voxel holds, if anything: which part of which drawn stand or substrate feature.
///
/// The index is into [`Stands::styles`], not into the flora's stands: two stands of one
/// species with the same foliage and moisture share a style only by coincidence, but the
/// presenter never needs to know which stand a cell came from — only how to paint it and
/// whether the cell beside it belongs to the same crown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// No plant here.
    None,
    /// A trunk cell: solid wood, a cylinder one voxel across.
    Trunk(u16),
    /// A crown cell. `heart` is the disc's centre column, over the trunk's top.
    Crown { style: u16, heart: bool },
    /// A site holding a seed cohort: a mark, not a block.
    Sprout(u16),
    /// A fallen log: horizontal dead wood cylinder on the support face.
    Log(u16),
    /// Leaf litter and organic detritus: a subtle textured mark on the floor.
    Litter(u16),
    /// Carrion / skeletal remnants on the floor.
    Carrion(u16),
    /// A glassfilm mark on the floor (roster R2b, [`FilmMark`]).
    Film(u16),
}

impl Part {
    /// Does this part fill its voxel's faces? Sprouts, litter and carrion do not — they
    /// are marks on the floor of an otherwise empty cell.
    pub fn is_block(self) -> bool {
        matches!(self, Part::Trunk(_) | Part::Crown { .. } | Part::Log(_))
    }

    /// The style this part paints with, if it paints at all.
    pub fn style(self) -> Option<u16> {
        match self {
            Part::None => None,
            Part::Trunk(s)
            | Part::Sprout(s)
            | Part::Log(s)
            | Part::Litter(s)
            | Part::Carrion(s)
            | Part::Film(s) => Some(s),
            Part::Crown { style, .. } => Some(style),
        }
    }

    /// Two crown cells of the same stand are one canopy, so the seam between them is not
    /// a silhouette edge. Anything else beside a crown cell is.
    fn same_crown(self, other: Part) -> bool {
        match (self, other) {
            (Part::Crown { style: a, .. }, Part::Crown { style: b, .. }) => a == b,
            _ => false,
        }
    }
}

/// The colours one stand paints with this frame, in linear light, already carrying its
/// crown fill and its wilt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// Wood: the trunk's mid tone.
    pub wood: [f32; 3],
    /// Canopy.
    pub crown: [f32; 3],
    /// The crown's centre.
    pub heart: [f32; 3],
}

/// Every stand of a frame, as voxels plus the styles they paint with.
///
/// Indexed `(z · width + x) · height + y`, the roof map's layout, so the presenter's
/// inner loop touches this grid the same way it touches that one.
pub struct Stands {
    width: u32,
    height: u32,
    depth: u32,
    /// The part in each voxel, stored only where one stands (R3-PACKER, [`SparseGrid`]).
    grid: SparseGrid<Part>,
    /// Every grid index this rebuild wrote, once each: what the next rebuild clears
    /// instead of the whole grid, and what a packer walks instead of every voxel.
    stamped: Vec<u32>,
    styles: Vec<Style>,
    /// This rebuild's style index for each `(model material, wilt level)`, or
    /// [`NO_STYLE`]: the model path's styles are shared across stands.
    model_styles: Vec<u16>,
    /// For each style a baked model's cells paint with, the species and the kind of cell
    /// it is (the GPU renderer's texture set and role); shorter than `styles` or `None`
    /// for every other.
    model_tags: Vec<Option<(Species, Tag)>>,
    /// Whether the latticevine's covered faces are drawn here as plain voxel cells (the
    /// default). The GPU renderer with textures on draws them as its tile layer instead.
    vine_cells: bool,
    /// Covered faces to draw instead of the flora's own: a fixture posing spur phases.
    cover_override: Option<Vec<FaceDraw>>,
    /// SEED-MARKS: the faces ground cover grows on that a view whose field was drawn as
    /// tufts no longer shows ([`Stands::set_covered_faces`]), sorted; no seed mark draws there.
    covered_faces: Option<std::sync::Arc<Vec<Site>>>,
    /// The covered faces changed since the last marks pass: the next walks every site.
    covered_moved: bool,
    /// Which flora stand (its index in `FloraView::stands`, plus one) placed each cell,
    /// 0 for a ground mark, a log or a vine; empty unless [`Stands::track_owners`] asked.
    /// The GPU renderer's lit tier reads it: the model never lets a stand shade itself.
    owner: SparseGrid<u32>,
    /// The owner [`Stands::place`] writes: the stand being stamped, or 0.
    placing: u32,
    /// PICK-STAND: the id of each stand of the last rebuild's `FloraView::stands`, by its
    /// index there (what [`Stands::owner`] answers), while owners are tracked: so
    /// [`Stands::owner_id`] names the stand a drawn cell belongs to after the view is gone.
    stand_ids: Vec<u64>,
    /// Whether styles carry the dossiers' emissive colours ([`Stands::set_emission`]):
    /// the GPU renderer's lit tier with emission on. Off, no style emits and the styles are
    /// exactly what they were before emission existed.
    emission: bool,
    /// Each style's emissive colour in linear light and whether its whole cell emits
    /// ([`colours::Glow`]), beside `styles`; shorter than it, or `None`, for a style that
    /// does not emit.
    emits: Vec<Option<([f32; 3], bool)>>,
    /// Each film mark's **drawn** strength, by site, ascending: it eases toward the site's
    /// [`FilmMark::strength`] on the frame clock ([`FILM_FADE_S`]), and a mark whose film
    /// is gone keeps drawing while it dims out. A sorted array, merged with the flora's
    /// film sites (also in site order) each rebuild.
    film_drawn: Vec<(cubarium_voxel_flora::Site, f32)>,
    /// When the last rebuild drew the film marks; `None` before the first, which draws
    /// every mark at its stock.
    film_clock: Option<std::time::Instant>,
    /// The clock the film eases on instead of the wall clock ([`Stands::set_film_now`]).
    film_now: Option<std::time::Instant>,
    /// While [`Some`], [`Stands::place`] records each part it would place here instead of
    /// writing the grid: the change-only rebuild's claims.
    collect: Option<Vec<(u32, Part)>>,
    /// The change-only rebuild's state ([`Stands::set_incremental`]), or `None` for the
    /// full rebuild every tick.
    inc: Option<Box<delta::Inc>>,
    /// **Foliage states**: each stand of a species with states, by id, its drawn state and
    /// cross-fade ([`model::FoliageTrack`]) and the rebuild that last advanced it. A stand
    /// not seen for a rebuild is forgotten, and starts settled if it comes back.
    foliage: rustc_hash::FxHashMap<u64, (model::FoliageTrack, u64, u8)>,
    /// This rebuild's number, for `foliage`.
    foliage_gen: u64,
    /// When the last rebuild advanced the fades (the film's clock), and the seconds since.
    fade_clock: Option<std::time::Instant>,
    fade_dt: f64,
    /// Seconds a fade between two foliage states takes ([`Stands::set_foliage_fade_s`]).
    fade_s: f64,
    /// Whether each plant model is drawn turned by its stand's quarter
    /// ([`Stands::set_plant_turn`]); on by default.
    turn: bool,
    /// RF-ENCODE: stamp the ground marks and the vine only, no stand ([`Stands::set_marks_only`]).
    marks_only: bool,
}

/// [`Stands::set_foliage_fade_s`]'s default: `VoxelConfig::foliage_fade_s`'s.
pub const FOLIAGE_FADE_S: f64 = 2.0;

/// A stand's **total** foliage fraction: its foliage over the capacity its wood carries
/// (`alpha · wood`), what picks its foliage state; 0 with no capacity.
pub fn total_foliage_fraction(stand: &Stand, sc: &cubarium_voxel_flora::SpeciesConfig) -> f64 {
    let cap = sc.alpha * stand.wood.max(0.0);
    if cap > 0.0 { stand.foliage / cap } else { 0.0 }
}

#[path = "stand_delta.rs"]
mod delta;
pub(crate) use delta::{StyleId, vine_key};

/// A glowcap at or below this wood is a button, which the dossier draws without its lip
/// (D1: "button | wood ≤ 0.02").
const GLOWCAP_BUTTON_WOOD: f64 = 0.02;

/// No style yet (and the one index a style never takes).
const NO_STYLE: u16 = u16::MAX;

/// What a stand's model stamp reads of the stand ([`Stands::model_inputs`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ModelInputs {
    /// Each foliage layer's fill, `stock / capacity`.
    pub(crate) foliage: [f64; MAX_FOLIAGE_LAYERS],
    pub(crate) wilt: u8,
    /// What the warm accents read: nectar held (1 or 0), the fruit crop over its cap, or
    /// (any other species) the parcel over one propagule package.
    pub(crate) ripe: f64,
    /// Whether the warm accents are fruit, each kept by its own share of `ripe`.
    pub(crate) fruit: bool,
    pub(crate) lip: colours::Lip,
    /// The species' cured colour while the stand is cured (and has one), else `None`.
    pub(crate) cured: Option<u32>,
    pub(crate) anchor: Cell,
    /// The foliage state drawn, for a species with states; `None` thins by layer.
    pub(crate) state: Option<StateDraw>,
    /// The fruit dressed on the model (BLOOMCROWN-FRUIT, [`super::fruit`]), while it hangs.
    pub(crate) crop: Option<super::fruit::FruitDraw>,
}

/// What a stand of a species with foliage states draws: its model's step and variant (the
/// ones [`model::PlantModel::pick_sized`] picks) and its state's track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StateDraw {
    pub(crate) step: usize,
    pub(crate) variant: usize,
    pub(crate) track: model::FoliageTrack,
}

/// Which existing part a model cell is drawn as, so it takes that part's lighting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PartKind {
    Trunk,
    Crown,
    Heart,
}

/// Everything a model cell's colours depend on ([`colours::plant`] plus the wilt tint and
/// whether the face shows its heart stripe), as a dense index for the per-rebuild cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModelKey {
    pub(crate) species: Species,
    pub(crate) tag: Tag,
    pub(crate) material: u8,
    pub(crate) band: u8,
    pub(crate) wilt: u8,
    pub(crate) heart: bool,
    pub(crate) ripe: bool,
    /// A glowcap lip cell's colony state while emission is on; [`colours::Lip::None`] for
    /// every other cell, so no other style splits.
    pub(crate) lip: colours::Lip,
    /// A crown cell (foliage, drape, fallen) of a cured stand whose species has a cured
    /// colour: drawn in it ([`colours::cured`]), no wilt on top.
    pub(crate) cured: bool,
}

impl ModelKey {
    const MATERIALS: usize = model::PALETTE.len();
    pub(crate) const COUNT: usize = Species::ALL.len()
        * 5
        * Self::MATERIALS
        * colours::BANDS as usize
        * model::WILT_LEVELS as usize
        * 4
        * 3
        * 2;

    pub(crate) fn index(self) -> usize {
        // The layer index does not change a colour; only the kind of cell does.
        let class = match self.tag {
            Tag::Trunk => 0,
            Tag::Foliage(_) => 1,
            Tag::Drape(_) => 2,
            Tag::Accent => 3,
            // Stamped as foliage ([`Stands::stamp_model`]); never a key of its own.
            Tag::Fallen(_) => 1,
            Tag::Fruit => 4,
        };
        // A hand-built test model's out-of-palette material paints as the first entry.
        let material = usize::from(self.material).min(Self::MATERIALS - 1);
        let mut i = self.species.index();
        i = i * 5 + class;
        i = i * Self::MATERIALS + material;
        i = i * colours::BANDS as usize + usize::from(self.band.min(colours::BANDS - 1));
        i = i * model::WILT_LEVELS as usize + usize::from(self.wilt.min(model::WILT_LEVELS - 1));
        ((i * 4 + usize::from(self.heart) * 2 + usize::from(self.ripe)) * 3 + self.lip as usize) * 2
            + usize::from(self.cured)
    }
}

/// **Where a stand is drawn**: its own face, except a fungus that shares its face with a
/// plant ([`FaceLayer`]) — it would sit in the plant's stem — which is drawn one column
/// over, on a neighbouring face at the same height: beside the stem, under the crown.
/// The neighbour is the first of the four, turning from one the stand's id picks, that
/// has a support face at that height, preferring one with no plant of its own; with none,
/// its own face. Placement only, with the existing glyphs and models: the look is Wrysk's.
pub(crate) fn drawn_site(view: &VoxelView<'_>, flora: FloraView<'_>, stand: &Stand) -> Site {
    if stand.place != FaceLayer::Fungus || flora.stand_at(stand.site).is_none() {
        return stand.site;
    }
    let c = view.config;
    let w = i64::from(c.width);
    const DIRS: [(i64, i64); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    let mut fallback = None;
    for k in 0..4 {
        let (dx, dz) = DIRS[(stand.id as usize + k) % 4];
        let x = (i64::from(stand.site.x) + dx).rem_euclid(w.max(1));
        let z = i64::from(stand.site.z) + dz;
        if z < 0 || z >= i64::from(c.depth) || !view.is_support(x, stand.site.y, z as u32) {
            continue;
        }
        let site = Site { x: x as u32, y: stand.site.y, z: z as u32 };
        if flora.stand_at(site).is_none() {
            return site;
        }
        fallback.get_or_insert(site);
    }
    fallback.unwrap_or(stand.site)
}

/// How a stand is drawn ([`as_drawn`]).
pub(crate) enum Drawn {
    /// Not at all: a fungus with no caps to show ([`cap_wood`]).
    Hidden,
    /// As it is.
    Same,
    /// As this copy: on another face ([`drawn_site`]), or a fungus sized by its caps.
    As(Stand),
}

/// **The mycelium a saprotroph is drawn at** (GLOWCAP-3-DRAW): the wood whose full cap set
/// is the caps the stand holds, `foliage / α`, or `None` when that is under `alive_min`
/// (caps fewer than the smallest living stand's full set) and nothing is drawn. Most of a
/// fungus is its mycelium, hidden in the litter and soil, and only the caps show; since
/// `foliage ≤ α · wood` this is never more than the stand's own wood, and a stand at full
/// caps draws exactly as its wood did. Every plant draws by its own wood (`Some(wood)`).
pub fn cap_wood(stand: &Stand, sc: &cubarium_voxel_flora::SpeciesConfig) -> Option<f64> {
    if sc.trophic != cubarium_voxel_flora::Trophic::Saprotroph {
        return Some(stand.wood);
    }
    let wood = if sc.alpha > 0.0 { stand.foliage.max(0.0) / sc.alpha } else { 0.0 };
    (wood >= sc.alive_min && wood > 0.0).then_some(wood.min(stand.wood.max(0.0)))
}

/// **The seed mark `g` draws** (SEED-MARKS): [`FloraView::seed_mark_shown`], which hides it
/// on a face the view's stands or field cover, and none on a face of `covered` (sorted: the
/// field's covered faces a tufted view no longer shows, [`Stands::set_covered_faces`]).
pub(crate) fn seed_mark_drawn(g: &cubarium_voxel_flora::Ground, flora: &FloraView<'_>, covered: &[Site]) -> Option<Species> {
    flora.seed_mark_shown(g).filter(|_| covered.binary_search(&g.site).is_err())
}

/// The legacy ground marks the stand rebuild compares ([`cubarium_session::view_state::ground_marks`]),
/// the seed's with [`seed_mark_drawn`]'s `covered` faces as well.
pub(crate) fn ground_marks_drawn(g: &cubarium_voxel_flora::Ground, flora: &FloraView<'_>, covered: &[Site]) -> [u8; 4] {
    let mut marks = cubarium_session::view_state::ground_marks(g, flora);
    if marks[3] != 0 && covered.binary_search(&g.site).is_ok() {
        marks[3] = 0;
    }
    marks
}

/// `stand` as it is drawn: on the face [`drawn_site`] picks, and a saprotroph at the size of
/// its caps ([`cap_wood`]) or not at all.
pub(crate) fn as_drawn(view: &VoxelView<'_>, flora: FloraView<'_>, stand: &Stand) -> Drawn {
    let sc = flora.config.species(stand.species);
    let Some(wood) = cap_wood(stand, sc) else {
        return Drawn::Hidden;
    };
    let site = drawn_site(view, flora, stand);
    if site == stand.site && wood == stand.wood {
        return Drawn::Same;
    }
    Drawn::As(Stand { site, wood, ..*stand })
}

/// The model cells of the plant **over** `stand`, when `stand` is the plant beneath on its
/// face ([`FaceLayer::Under`]) and the top plant has a model: the trunk [`stamp_model`]
/// draws the cover in front of ([`in_front_of_trunk`]), and the top plant's id (its turn,
/// [`model::plant_quarter`]).
pub(crate) fn over_cells<'l>(
    lib: &'l ModelLibrary,
    flora: FloraView<'_>,
    stand: &Stand,
) -> Option<(&'l [ModelCell], u64)> {
    if stand.place != FaceLayer::Under {
        return None;
    }
    let top = flora.stand_at(stand.site)?;
    Some((model_cells(lib, flora, top)?, top.id))
}

/// Where a cell of the plant beneath is drawn when the top plant's trunk stands in it
/// (package RENDER-UNDER): the first cell toward the camera (`z − 1`, `z − 2`, …) in the
/// same `x` and `y` that the trunk does not hold, so the cover reads at the trunk's foot
/// instead of vanishing inside it. `trunk` is the top plant's trunk cells, sorted; `None`
/// when the cell walks off the world's front edge. A cell outside the trunk stays put.
fn in_front_of_trunk(trunk: &[(i64, u32, u32)], cell: Cell) -> Option<Cell> {
    let mut z = cell.z;
    while trunk.binary_search(&(cell.x, cell.y, z)).is_ok() {
        z = z.checked_sub(1)?;
    }
    Some(Cell { z, ..cell })
}

/// The cells of `stand`'s model at its crown height, if the library has one.
fn model_cells<'l>(
    lib: &'l ModelLibrary,
    flora: FloraView<'_>,
    stand: &Stand,
) -> Option<&'l [ModelCell]> {
    let sc = flora.config.species(stand.species);
    lib.plant(stand.species)?.select_sized(
        sc.crown_height_m_at(stand.wood),
        sc.crown_radius_m_at(stand.wood),
        stand.id,
    )
}

/// What a stand's model stamp reads of the stand, beside its model's cells, with its foliage
/// state `state` ([`Stands::model_inputs`]; RF-ENCODE's instance records read it too).
/// `emission`: whether styles carry the dossiers' emission ([`Stands::set_emission`]).
pub(crate) fn model_inputs_of(flora: FloraView<'_>, stand: &Stand, emission: bool, state: Option<StateDraw>) -> ModelInputs {
    let sc = flora.config.species(stand.species);
    let foliage = cubarium_session::view_state::foliage_fractions(stand, sc);
    let wilt = model::wilt_level(stand.moisture);
    let ripe = cubarium_session::view_state::ripeness(stand, sc);
    let fruit = stand.species == Species::Lanternberry;
    // A glowcap's lip by its colony state (D1): none on a button (wood at most
    // 0.02), full once the parcel holds half a package, half while fruiting between.
    // The model keeps no peak, so a spent colony reads as fruiting.
    let lip = if emission && stand.species == Species::Glowcap {
        if stand.wood <= GLOWCAP_BUTTON_WOOD {
            colours::Lip::None
        } else if ripe >= model::RIPE_AT {
            colours::Lip::Ripe
        } else {
            colours::Lip::Fruiting
        }
    } else {
        colours::Lip::None
    };
    // A glowcap on dead wood perches on the log, as the glyph does: the log is drawn
    // in the cell above the face, and the fungus grows out of it.
    let on_log = stand.species == Species::Glowcap
        && flora
            .ground
            .binary_search_by_key(&stand.site, |g| g.site)
            .is_ok_and(|i| cubarium_session::view_state::detritus_visible(flora.ground[i].dead_wood));
    let anchor = Cell {
        x: i64::from(stand.site.x),
        y: stand.site.y + 1 + u32::from(on_log),
        z: stand.site.z,
    };
    let cured = (stand.cured && sc.cured_srgb != 0).then_some(sc.cured_srgb);
    let crop = super::fruit::FruitDraw::of(stand, sc);
    ModelInputs {
        foliage,
        wilt,
        ripe,
        fruit,
        lip,
        cured,
        anchor,
        state,
        crop,
    }
}

/// **The colours of one model colour key** ([`Stands::model_style`]): [`colours::plant`]'s
/// swatch, cured and wilted as the key says, in linear light; and its emission when
/// `emission` is on. `cured`: the stand's cured colour, for a key with `cured` set. RF-ENCODE
/// fills the GPU colour table's rows with it.
pub(crate) fn model_colours(key: ModelKey, cured: Option<u32>, emission: bool) -> (Style, Option<colours::Glow>) {
    let mut sw = colours::plant(key.species, key.tag, key.material, key.band, key.ripe);
    if key.cured
        && let Some(straw) = cured
    {
        sw = colours::cured(key.species, sw, straw);
    }
    let wilt = f32::from(key.wilt) / f32::from(model::WILT_LEVELS - 1);
    let c = |rgb| wilted(srgb_linear(rgb), wilt);
    let style = Style {
        wood: c(sw.shadow),
        crown: c(sw.body),
        heart: c(sw.glint),
    };
    let glow = emission
        .then(|| colours::plant_emission(key.species, key.tag, key.material, key.ripe, key.lip))
        .flatten();
    (style, glow)
}

impl Stands {
    /// An empty grid for a world of this shape.
    pub fn empty(width: u32, height: u32, depth: u32) -> Stands {
        Stands {
            width,
            height,
            depth,
            grid: SparseGrid::new(width as usize * height as usize * depth as usize, Part::None),
            stamped: Vec::new(),
            styles: Vec::new(),
            model_styles: vec![NO_STYLE; ModelKey::COUNT],
            model_tags: Vec::new(),
            vine_cells: true,
            cover_override: None,
            covered_faces: None,
            covered_moved: false,
            owner: SparseGrid::new(0, 0),
            placing: 0,
            stand_ids: Vec::new(),
            emission: false,
            emits: Vec::new(),
            film_drawn: Vec::new(),
            film_clock: None,
            film_now: None,
            collect: None,
            inc: None,
            foliage: rustc_hash::FxHashMap::default(),
            foliage_gen: 0,
            fade_clock: None,
            fade_dt: 0.0,
            fade_s: FOLIAGE_FADE_S,
            turn: true,
            marks_only: false,
        }
    }

    /// RF-ENCODE: from the next rebuild on, stamp only the ground marks (logs, litter, film,
    /// carrion, sprouts) and the vine, no stand: the encoder's mark pass, with the stands
    /// drawn as GPU instances. Off by default.
    pub(crate) fn set_marks_only(&mut self, on: bool) {
        self.marks_only = on;
    }

    /// Whether plant models are drawn turned (the default): each stand by the quarter its
    /// id hashes to ([`model::plant_quarter`]), so stands of one species do not all face
    /// the same way. Off, every model faces as baked. Drawing only.
    pub fn set_plant_turn(&mut self, on: bool) {
        self.turn = on;
    }

    /// The quarter turn a stand's model is drawn at: [`model::plant_quarter`] of its id,
    /// or 0 with turning off.
    pub(crate) fn plant_quarter(&self, stand_id: u64) -> u8 {
        if self.turn { model::plant_quarter(stand_id) } else { 0 }
    }

    /// Seconds a stand takes to cross-fade between two foliage states (`0`: at once). A
    /// negative or NaN value is taken as 0.
    pub fn set_foliage_fade_s(&mut self, seconds: f64) {
        self.fade_s = if seconds > 0.0 { seconds } else { 0.0 };
    }

    /// Rebuild only what changed from the next rebuild on ([`delta`]): each stand, mark
    /// and the vine is restamped only when what it draws from moved, and
    /// [`Stands::dirty`] names the cells whose part or style may have changed. The grid,
    /// its owners and styles read as the full rebuild's would, except that a style index
    /// is kept across rebuilds for as long as what it names exists.
    pub fn set_incremental(&mut self, on: bool) {
        self.inc = on.then(|| Box::new(delta::Inc::default()));
    }

    /// The change-only rebuild starts again from nothing at its next rebuild (the terrain
    /// moved, or the world is another one): every cell it had stamped is dirty.
    pub fn reset_incremental(&mut self) {
        if let Some(inc) = &mut self.inc {
            inc.reset = true;
        }
    }

    /// **DIG-512**: the terrain's solidity flipped at `cells` (`(x, y, z)`, `x` in
    /// `0..width`) since the last rebuild. The change-only rebuild then restamps only the
    /// stands, marks and vine that can reach those cells ([`delta::Touch`]) instead of
    /// starting again from nothing ([`Stands::reset_incremental`]); past
    /// [`delta::TOUCH_CELLS_MAX`] cells it does start again. Nothing for the full rebuild,
    /// which reads the terrain every time.
    pub fn terrain_flipped(&mut self, cells: impl IntoIterator<Item = (u32, u32, u32)>) {
        let Some(inc) = &mut self.inc else { return };
        if inc.reset {
            return;
        }
        if !inc.touch.get_or_insert_with(Default::default).add(cells) {
            inc.touch = None;
            inc.reset = true;
        }
    }

    /// Whether rebuilds are change-only ([`Stands::set_incremental`]): then an empty
    /// [`Stands::dirty`] means the last rebuild moved nothing.
    pub fn incremental(&self) -> bool {
        self.inc.is_some()
    }

    /// The grid cells (`(z · width + x) · height + y`) whose part, owner or style the last
    /// change-only rebuild may have changed; empty for the full rebuild.
    pub fn dirty(&self) -> &[u32] {
        self.inc.as_ref().map_or(&[][..], |inc| &inc.dirty[..])
    }

    /// Ease the film marks on this clock instead of the wall clock; `None` goes back to it.
    pub fn set_film_now(&mut self, now: Option<std::time::Instant>) {
        self.film_now = now;
    }

    /// MARKS (the reference walk, for tests and the `--check-film` probe): the change-only
    /// rebuild visits every moving film mark every rebuild, as before the film's schedule. Set
    /// it after [`Stands::set_incremental`] and before the first rebuild.
    #[doc(hidden)]
    pub fn set_film_every(&mut self, on: bool) {
        if let Some(inc) = &mut self.inc {
            inc.film_every = on;
        }
    }

    /// Grid index `i` as `(x, y, z)`.
    #[inline]
    pub fn xyz(&self, i: u32) -> (u32, u32, u32) {
        let (w, h) = (self.width as usize, self.height as usize);
        let i = i as usize;
        let (col, y) = (i / h, i % h);
        ((col % w) as u32, y as u32, (col / w) as u32)
    }

    /// The part at grid index `i` (`(z · width + x) · height + y`).
    #[inline]
    pub fn at_index(&self, i: u32) -> Part {
        self.grid.get(i as usize)
    }

    /// Every grid index something stands in, in no particular order.
    pub fn stamped(&self) -> impl Iterator<Item = u32> + '_ {
        self.stamped.iter().copied()
    }

    /// How many crown cells column `(x, z)` holds.
    pub fn crowns_in_column(&self, x: u32, z: u32) -> u16 {
        let h = self.height as usize;
        let at = (z as usize * self.width as usize + x as usize) * h;
        self.grid.count_in(at..at + h, |p| matches!(p, Part::Crown { .. })) as u16
    }

    /// A new style for `id` (the full rebuild: a fresh index every time), or in the
    /// change-only rebuild the index `id` already has, its colours updated. `None` when
    /// the indices are spent.
    /// RB-PACK-2: the styles held (a new one past `u16::MAX - 1` is refused).
    pub(crate) fn style_count(&self) -> usize {
        self.styles.len()
    }

    fn new_style(&mut self, id: StyleId, style: Style) -> Option<u16> {
        if let Some(inc) = &mut self.inc {
            if let Some(&s) = inc.style_ids.get(&id) {
                let held = &mut self.styles[usize::from(s)];
                if *held != style {
                    *held = style;
                    inc.restyled = true;
                }
                return Some(s);
            }
            let s = u16::try_from(self.styles.len()).ok().filter(|&s| s != NO_STYLE)?;
            self.styles.push(style);
            inc.style_ids.insert(id, s);
            return Some(s);
        }
        let s = u16::try_from(self.styles.len()).ok().filter(|&s| s != NO_STYLE)?;
        self.styles.push(style);
        Some(s)
    }

    /// Give styles the dossiers' emissive colours ([`colours::plant_emission`],
    /// [`colours::vine_emission`]) from the next rebuild on.
    pub fn set_emission(&mut self, on: bool) {
        if self.emission != on {
            // Both vine and model styles cache emission, even when their claims stay put.
            self.reset_incremental();
            self.emission = on;
        }
    }

    /// The emissive colour a part paints its emitting texels in, in linear light, or
    /// `None`.
    #[inline]
    pub fn emission(&self, part: Part) -> Option<[f32; 3]> {
        self.glow(part).map(|g| g.0)
    }

    /// Whether every texel of an emitting part's cell emits, not only the ones its glyph
    /// marks ([`colours::Glow::whole`]).
    #[inline]
    pub fn emits_whole(&self, part: Part) -> bool {
        self.glow(part).is_some_and(|g| g.1)
    }

    #[inline]
    fn glow(&self, part: Part) -> Option<([f32; 3], bool)> {
        let s = usize::from(part.style()?);
        self.emits.get(s).copied().flatten()
    }

    fn set_emit(&mut self, style: u16, glow: Option<colours::Glow>) {
        if let Some(g) = glow {
            let s = usize::from(style);
            if self.emits.len() <= s {
                self.emits.resize(s + 1, None);
            }
            self.emits[s] = Some((srgb_linear(g.rgb), g.whole));
        }
    }

    /// Record which stand placed each cell ([`Stands::owner`]) from the next rebuild on.
    pub fn track_owners(&mut self) {
        self.owner = SparseGrid::new(self.grid.len(), 0);
    }

    /// The index in `FloraView::stands` of the stand that placed the part in this voxel,
    /// or `None` for an empty cell, a mark, a log or a vine, or when owners are not
    /// tracked.
    #[inline]
    pub fn owner(&self, x: i64, y: u32, z: u32) -> Option<usize> {
        if self.owner.is_empty() || y >= self.height || z >= self.depth {
            return None;
        }
        let o = self.owner.get(self.index(x, y, z)).checked_sub(1)?;
        match &self.inc {
            // The change-only grid records the stand's slot, which outlives its index.
            Some(inc) => inc.k_of_slot.get(o as usize).map(|&k| k as usize),
            None => Some(o as usize),
        }
    }

    /// **The id of the flora stand whose part is drawn in this voxel** (PICK-STAND: what the
    /// free camera's pick names under the cursor), as of the last rebuild; `None` where
    /// [`Stands::owner`] has none.
    pub fn owner_id(&self, x: i64, y: u32, z: u32) -> Option<u64> {
        self.owner(x, y, z).and_then(|k| self.stand_ids.get(k).copied())
    }

    /// Rebuild from a flora view with the **dev-mode glyphs**: every stand drawn by
    /// [`parts_of`]. Reuses the allocation: the presenter calls this every frame.
    pub fn rebuild(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>) {
        self.rebuild_inner(view, flora, None, None);
    }

    /// Rebuild from a flora view with the **baked models**
    /// ([`crate::voxel::model`]): each stand stamps its species' model at the step
    /// nearest its crown height, in the variant its id picks, thinned by its own layer
    /// stocks. A species the library has no model for, or a library baked for another
    /// voxel size, draws [`parts_of`] exactly as [`Stands::rebuild`] does.
    pub fn rebuild_with(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, lib: &ModelLibrary) {
        let lib = lib.serves(view.config.voxel_m).then_some(lib);
        self.rebuild_inner(view, flora, lib, None);
    }

    /// Rebuild the encoder's ground marks from the sites changed since its last snapshot.
    pub(crate) fn rebuild_marks(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, sites: Option<&[cubarium_voxel_flora::Site]>) {
        debug_assert!(self.marks_only && self.inc.is_some());
        self.rebuild_inner(view, flora, None, sites);
    }

    /// The film's clock this rebuild.
    fn film_clock_now(&self) -> std::time::Instant {
        self.film_now.unwrap_or_else(std::time::Instant::now)
    }

    fn rebuild_inner(
        &mut self,
        view: &VoxelView<'_>,
        flora: FloraView<'_>,
        lib: Option<&ModelLibrary>,
        ground_sites: Option<&[cubarium_voxel_flora::Site]>,
    ) {
        let c = view.config;
        self.advance_fade_clock();
        // The rebuild's stand ids by index, for [`Stands::owner_id`].
        let mut ids = std::mem::take(&mut self.stand_ids);
        ids.clear();
        if !self.owner.is_empty() {
            ids.extend(flora.stands.iter().map(|s| s.id));
        }
        self.stand_ids = ids;
        if (self.width, self.height, self.depth) != (c.width, c.height, c.depth) {
            let stand_ids = std::mem::take(&mut self.stand_ids);
            let (vine_cells, cover_override) = (self.vine_cells, self.cover_override.take());
            let covered_faces = self.covered_faces.take();
            let owners = !self.owner.is_empty();
            let emission = self.emission;
            let (incremental, film_now) = (self.inc.is_some(), self.film_now);
            let film_every = self.inc.as_ref().is_some_and(|i| i.film_every);
            let (fade_s, turn, marks_only) = (self.fade_s, self.turn, self.marks_only);
            *self = Stands::empty(c.width, c.height, c.depth);
            self.fade_s = fade_s;
            self.turn = turn;
            self.marks_only = marks_only;
            self.vine_cells = vine_cells;
            self.emission = emission;
            self.cover_override = cover_override;
            self.covered_faces = covered_faces;
            self.film_now = film_now;
            self.set_incremental(incremental);
            self.set_film_every(film_every);
            if owners {
                self.track_owners();
            }
            self.stand_ids = stand_ids;
        } else if self.inc.is_some() {
            return delta::rebuild(self, view, flora, lib, ground_sites);
        } else {
            // Only what the last rebuild stamped: the grid is otherwise all empty.
            for i in self.stamped.drain(..) {
                self.grid.set(i as usize, Part::None);
            }
            self.styles.clear();
            self.model_tags.clear();
            self.emits.clear();
        }
        if self.inc.is_some() {
            return delta::rebuild(self, view, flora, lib, ground_sites);
        }
        self.model_styles.fill(NO_STYLE);
        // Stands arrive in site order, which is the order the styles are pushed in, so
        // the grid is a pure function of the view and not of any iteration accident.
        let stands = if self.marks_only { &[][..] } else { flora.stands };
        for (k, stand) in stands.iter().enumerate() {
            self.placing = k as u32 + 1;
            let drawn = as_drawn(view, flora, stand);
            let stand = match &drawn {
                Drawn::Hidden => continue,
                Drawn::Same => stand,
                Drawn::As(s) => s,
            };
            if let Some((lib, cells)) = lib.and_then(|lib| model_cells(lib, flora, stand).map(|c| (lib, c))) {
                let over = over_cells(lib, flora, stand);
                if !self.stamp_model(view, lib, flora, stand, cells, over) {
                    break;
                }
                continue;
            }
            let Some(style) = self.new_style(StyleId::Stand(stand.id), style_of(flora, stand)) else {
                break; // more than 65 535 stands in one strip: refuse to alias styles.
            };
            for (cell, part) in parts_of_in(flora, stand, style, torus_depth(view)) {
                self.place(view, cell, part);
            }
        }
        self.placing = 0;
        // Dead wood (fallen logs): rendered where dead_wood is above threshold.
        for g in flora.ground {
            if cubarium_session::view_state::detritus_visible(g.dead_wood) {
                let Some(style) = self.new_style(StyleId::Log, log_style()) else {
                    break;
                };
                self.place(
                    view,
                    Cell {
                        x: i64::from(g.site.x),
                        y: g.site.y + 1,
                        z: g.site.z,
                    },
                    Part::Log(style),
                );
            }
        }
        // Leaf litter and organic detritus on the soil.
        for g in flora.ground {
            if cubarium_session::view_state::detritus_visible(g.litter) {
                let Some(style) = self.new_style(StyleId::Litter, litter_style()) else {
                    break;
                };
                self.place(
                    view,
                    Cell {
                        x: i64::from(g.site.x),
                        y: g.site.y + 1,
                        z: g.site.z,
                    },
                    Part::Litter(style),
                );
            }
        }
        // Glassfilm (roster R2b): one floor mark per film site, its tint following the
        // site's stock, eased on the frame clock.
        self.place_film(view, flora);
        // Carrion / remains.
        for g in flora.ground {
            if cubarium_session::view_state::detritus_visible(g.carrion) {
                let Some(style) = self.new_style(StyleId::Carrion, carrion_style()) else {
                    break;
                };
                self.place(
                    view,
                    Cell {
                        x: i64::from(g.site.x),
                        y: g.site.y + 1,
                        z: g.site.z,
                    },
                    Part::Carrion(style),
                );
            }
        }
        // Then the seed banks, also in site order: one sprout mark per site whose seed
        // landed recently or is about to sprout (package SM), in that species' colours. A
        // bank that is only waiting draws nothing, nor does a face ground cover holds
        // ([`FloraView::seed_mark_shown`]).
        for g in flora.ground {
            let Some(species) = seed_mark_drawn(g, &flora, self.covered()) else {
                continue;
            };
            let Some(style) = self.new_style(StyleId::Seed(species.index() as u8), seed_style(species)) else {
                break;
            };
            self.place(
                view,
                Cell {
                    x: i64::from(g.site.x),
                    y: g.site.y + 1,
                    z: g.site.z,
                },
                Part::Sprout(style),
            );
        }
        if self.vine_cells {
            self.place_vines(view, flora);
        }
    }

    /// Draw the latticevine as plain voxels or not (see [`Stands::vine_cells`]).
    pub fn set_vine_cells(&mut self, on: bool) {
        if self.vine_cells != on {
            self.reset_incremental();
            self.vine_cells = on;
        }
    }

    /// Draw these covered faces instead of the flora's own; `None` goes back to them.
    pub fn set_cover_draws(&mut self, draws: Option<Vec<FaceDraw>>) {
        self.cover_override = draws;
    }

    /// **The faces ground cover grows on beyond what the view shows** (SEED-MARKS): with
    /// the field drawn as tufts, the views the renderer reads have no field, and a tuft
    /// stands on only some covered faces, so the field's covered faces come beside the
    /// view ([`crate::voxel::tufts::Tufts::covered`]), sorted by site. No seed mark draws
    /// on them. `None`: the view's own stands and field say it all.
    pub fn set_covered_faces(&mut self, covered: Option<std::sync::Arc<Vec<Site>>>) {
        let same = match (&self.covered_faces, &covered) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.covered_moved = true;
            self.covered_faces = covered;
        }
    }

    /// [`Stands::set_covered_faces`]' faces, empty when none were given.
    pub(crate) fn covered(&self) -> &[Site] {
        self.covered_faces.as_deref().map_or(&[], Vec::as_slice)
    }

    /// The latticevine's covered faces as plain voxel cells, last: each is a crown cell
    /// in the air voxel in front of its face ([`vine::cells`]), in [`colours::vine`]'s
    /// colours, and a cell anything else already stands in keeps what it has — the
    /// organism wins. A face whose spur is in bud, flower or fruit is a heart cell, so the
    /// accent's glint runs down its middle.
    fn place_vines(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>) {
        let draws = match &self.cover_override {
            Some(d) => d.clone(),
            None => flora.cover.draw(),
        };
        if draws.is_empty() {
            return;
        }
        let cells = vine::cells(&draws, view.config, |id| flora.cover.vine(id).map(|v| v.root));
        let mut styles = [None::<u16>; 3 * 4];
        for c in cells {
            let i = self.index(i64::from(c.x), c.y, c.z);
            // A claim is placed whatever the cell holds: the change-only rebuild gives a vine
            // the lowest rank instead.
            if self.collect.is_none() && self.grid.get(i) != Part::None {
                continue;
            }
            let Some(part) = self.vine_part(c.density, c.accent, &mut styles) else { return };
            self.place(
                view,
                Cell {
                    x: i64::from(c.x),
                    y: c.y,
                    z: c.z,
                },
                part,
            );
        }
    }

    fn vine_part(&mut self, density: vine::Density, accent: vine::Accent, styles: &mut [Option<u16>; 12]) -> Option<Part> {
        let key = density as usize * 4 + accent as usize;
        let style = match styles[key] {
            Some(style) => style,
            None => {
                let sw = colours::vine(density, accent);
                let style = self.new_style(StyleId::Vine(key as u8), Style {
                    wood: srgb_linear(sw.shadow),
                    crown: srgb_linear(sw.body),
                    heart: srgb_linear(sw.glint),
                })?;
                if self.emission {
                    let glow = colours::vine_emission(accent).map(|rgb| colours::Glow { rgb, whole: false });
                    self.set_emit(style, glow);
                }
                styles[key] = Some(style);
                style
            }
        };
        Some(Part::Crown { style, heart: accent != vine::Accent::None })
    }

    /// What a stand's model stamp reads of the stand, beside its model's cells.
    fn model_inputs(&mut self, lib: &ModelLibrary, flora: FloraView<'_>, stand: &Stand) -> ModelInputs {
        let state = self.foliage_state(lib, flora, stand);
        model_inputs_of(flora, stand, self.emission, state)
    }

    /// Advance the foliage fades' clock one rebuild: the film's clock
    /// ([`Stands::set_film_now`]), so a capture fades on its own frames. Also forgets the
    /// stands the last rebuild did not see.
    fn advance_fade_clock(&mut self) {
        let now = self.film_clock_now();
        self.fade_dt = match self.fade_clock.replace(now) {
            None => 0.0,
            Some(then) => now.saturating_duration_since(then).as_secs_f64(),
        };
        let last = self.foliage_gen;
        self.foliage.retain(|_, (_, seen, _)| *seen == last);
        self.foliage_gen += 1;
    }

    /// The foliage state `stand` draws this rebuild, or `None` for a species without
    /// states: one whose model carries a single state or whose config names no threshold
    /// (`SpeciesConfig::foliage_state_below`). The state follows the stand's **total**
    /// foliage fraction ([`total_foliage_fraction`]) with the species' hysteresis
    /// ([`model::next_state`]) and moves by a cross-fade over [`Stands::set_foliage_fade_s`]
    /// on the frame clock ([`model::FoliageTrack::advance`]). Advanced once per rebuild, so
    /// asking twice in one rebuild gives the same answer. A stand seen for the first time
    /// starts settled in the state its fraction picks.
    /// RB-PACK: per index of the last rebuild's `FloraView::stands`, whether the stand there
    /// is the same value as at the rebuild before (with the flora config, library and turn
    /// unchanged), and that rebuild's sequence number; `None` when the rebuild is not the
    /// change-only one or something besides the stands moved.
    pub(crate) fn unchanged(&self) -> Option<(u64, &[bool])> {
        self.inc.as_ref().filter(|i| i.same_ok).map(|i| (i.seq(), i.same.as_slice()))
    }

    /// RB-PACK: for a stand whose value has not moved since the last rebuild (the change-only
    /// rebuild's fast path): whether its foliage track, if it has one, is settled **at the
    /// state it was last aimed at** — then this rebuild's [`Stands::foliage_state`] would aim
    /// it where it is ([`model::next_state`] is idempotent at one fraction) and leave it —
    /// and if so, mark it seen in rebuild `gen` as that call would. A stand with no track (no
    /// states) is settled; one fading is not, nor (RB-PACK-2, Astra P2) one that finished a
    /// fade short of a later aim (A → B asked on to C mid-fade ends settled in B, C owed).
    pub(crate) fn foliage_settled(&mut self, stand_id: u64, generation: u64) -> bool {
        match self.foliage.get_mut(&stand_id) {
            None => true,
            Some(e) if e.0.is_fading() || e.0.state() != e.2 => false,
            Some(e) => {
                e.1 = generation;
                true
            }
        }
    }

    fn foliage_state(&mut self, lib: &ModelLibrary, flora: FloraView<'_>, stand: &Stand) -> Option<StateDraw> {
        let model = lib.plant(stand.species)?;
        let sc = flora.config.species(stand.species);
        let n = model.state_count().min(sc.foliage_state_below.len() + 1);
        if n < 2 {
            return None;
        }
        let below = &sc.foliage_state_below[..n - 1];
        let (step, variant) = model.pick_sized(
            sc.crown_height_m_at(stand.wood),
            sc.crown_radius_m_at(stand.wood),
            stand.id,
        )?;
        let f = total_foliage_fraction(stand, sc);
        let this = self.foliage_gen;
        let (dt, fade_s) = (self.fade_dt, self.fade_s);
        let fresh = || {
            let at = model::state_at(f, below) as u8;
            (model::FoliageTrack::settled(at), this, at)
        };
        let entry = self.foliage.entry(stand.id).or_insert_with(fresh);
        if usize::from(entry.0.from.max(entry.0.to)) >= n {
            *entry = fresh();
        }
        if entry.1 != this {
            let aim = model::next_state(usize::from(entry.0.state()), f, below, sc.foliage_state_hysteresis);
            entry.0.advance(aim as u8, dt, fade_s);
            entry.1 = this;
            entry.2 = aim as u8;
        }
        Some(StateDraw {
            step,
            variant,
            track: entry.0,
        })
    }

    /// Stamp one stand's model cells. False when the styles would alias (the strip's
    /// 65 535-style cap), which stops the stand loop as the glyph path does.
    ///
    /// `cells` is the stand's model at its step and variant in the full state. A species
    /// with foliage states draws the state its track names ([`Stands::foliage_state`]),
    /// whole: no layer thins it. Mid-fade it draws [`model::fade_cells`] of the two.
    fn stamp_model(
        &mut self,
        view: &VoxelView<'_>,
        lib: &ModelLibrary,
        flora: FloraView<'_>,
        stand: &Stand,
        cells: &[ModelCell],
        over: Option<(&[ModelCell], u64)>,
    ) -> bool {
        let ModelInputs {
            foliage,
            wilt,
            ripe,
            fruit,
            lip,
            cured,
            anchor,
            state,
            crop,
        } = self.model_inputs(lib, flora, stand);
        // The model's highest cell: each cell's colour comes from its height in the model.
        // Read off the full state, so a cell keeps its colour across the states.
        let top = cells.iter().map(|m| m.offset[1]).max().unwrap_or(0);
        // Turned about the anchor; the callbacks get each cell's unturned offset, so its
        // band, thinning and fruit hash do not move with the turn.
        let quarter = self.plant_quarter(stand.id);
        let faded;
        let (cells, foliage): (&[ModelCell], &[f64]) = match state {
            None => (cells, &foliage[..]),
            Some(sd) => {
                let step = lib.plant(stand.species).map(|m| &m.steps[sd.step]);
                let at = |k: u8| step.and_then(|st| st.cells(sd.variant, usize::from(k))).unwrap_or(cells);
                if sd.track.is_fading() {
                    faded = model::fade_cells(at(sd.track.from), at(sd.track.to), stand.id, sd.track.blend);
                    (&faded[..], &[][..])
                } else {
                    (at(sd.track.to), &[][..])
                }
            }
        };
        // BLOOMCROWN-FRUIT: the fruit in place of the pod, the vanes folded into its collar.
        let dressed = crop.map(|d| super::fruit::dress(cells, d, lib.voxel_m().unwrap_or(0.0)));
        let cells: &[ModelCell] = dressed.as_ref().map_or(cells, |d| &d.cells[..]);
        let fruit_ramp = dressed.as_ref().map(|d| (d.base, d.top));
        let fruit_ripe = crop.is_some_and(|d| d.ripe);
        // The plant beneath: the top plant's trunk cells (it shares this anchor), and the
        // beneath plant's own cells outside them, so a cell moved in front of the trunk
        // never lands on one the model already draws.
        let mut trunk = Vec::new();
        let mut own = Vec::new();
        if let Some((over, over_id)) = over {
            let over_quarter = self.plant_quarter(over_id);
            model::each_plant_cell(over, anchor, stand.id, over_quarter, &[], view, |c, m| {
                if m.tag == Tag::Trunk {
                    trunk.push((c.x, c.y, c.z));
                }
            });
            trunk.sort_unstable();
            if !trunk.is_empty() {
                model::each_plant_cell(cells, anchor, stand.id, quarter, foliage, view, |c, _| {
                    if trunk.binary_search(&(c.x, c.y, c.z)).is_err() {
                        own.push((c.x, c.y, c.z));
                    }
                });
                own.sort_unstable();
            }
        }
        let mut ok = true;
        model::each_plant_cell(cells, anchor, stand.id, quarter, foliage, view, |cell, m| {
            if !ok {
                return;
            }
            let cell = if trunk.is_empty() {
                cell
            } else {
                let Some(front) = in_front_of_trunk(&trunk, cell) else {
                    return;
                };
                if front != cell {
                    let key = (front.x, front.y, front.z);
                    match own.binary_search(&key) {
                        Ok(_) => return,
                        Err(at) => own.insert(at, key),
                    }
                }
                front
            };
            // A fallen foliage cell is that layer's foliage at the top of its ramp: on the
            // ground it would otherwise take the ramp's dark base.
            let (tag, band) = match m.tag {
                Tag::Fallen(i) => (Tag::Foliage(i), colours::BANDS - 1),
                // A plate's band is its height up the full fruit.
                Tag::Fruit => {
                    let (base, top) = fruit_ramp.unwrap_or((0, 0));
                    (Tag::Fruit, colours::band(m.offset[1] - base, top - base))
                }
                t => (t, colours::band(m.offset[1], top)),
            };
            let (tint, ripe_key, part) = match tag {
                Tag::Trunk => (0, true, PartKind::Trunk),
                // A plate is drawn as crown (its seams are crown edges), never wilted.
                Tag::Fruit => (0, fruit_ripe, PartKind::Crown),
                // A cured crown takes no wilt on top (as the glyph path's).
                Tag::Foliage(_) | Tag::Drape(_) | Tag::Fallen(_) if cured.is_some() => (0, true, PartKind::Crown),
                Tag::Foliage(_) | Tag::Drape(_) | Tag::Fallen(_) => (wilt, true, PartKind::Crown),
                Tag::Accent => {
                    let shown = m.material != model::WARM
                        || if fruit {
                            model::keeps(stand.id, m.offset, model::FRUIT_LAYER, ripe)
                        } else {
                            ripe >= model::RIPE_AT
                        };
                    (0, shown, PartKind::Heart)
                }
            };
            let key = ModelKey {
                species: stand.species,
                tag,
                material: m.material,
                band,
                wilt: tint,
                heart: part == PartKind::Heart,
                ripe: ripe_key,
                lip: if matches!(tag, Tag::Foliage(_))
                    && m.material == model::named_index("p2")
                {
                    lip
                } else {
                    colours::Lip::None
                },
                cured: cured.is_some() && part == PartKind::Crown && tag != Tag::Fruit,
            };
            let Some(style) = self.model_style(key, cured) else {
                ok = false;
                return;
            };
            let part = match part {
                PartKind::Trunk => Part::Trunk(style),
                PartKind::Crown => Part::Crown {
                    style,
                    heart: false,
                },
                PartKind::Heart => Part::Crown { style, heart: true },
            };
            self.place(view, cell, part);
        });
        ok
    }

    /// The style of one model cell's colour key: one per key per rebuild, shared by every
    /// stand, so a meadow is a handful of styles and not one per stand. `None` when the
    /// strip is out of styles. The colours are [`colours::plant`]'s.
    /// `cured`: the stand's cured colour, for a key with `cured` set.
    fn model_style(&mut self, key: ModelKey, cured: Option<u32>) -> Option<u16> {
        let index = key.index();
        let cached = self.model_styles[index];
        if cached != NO_STYLE {
            return Some(cached);
        }
        let style = u16::try_from(self.styles.len())
            .ok()
            .filter(|&s| s != NO_STYLE)?;
        let (colours, glow) = model_colours(key, cured, self.emission);
        self.styles.push(colours);
        self.model_tags.resize(self.styles.len(), None);
        self.model_tags[usize::from(style)] = Some((key.species, key.tag));
        self.set_emit(style, glow);
        self.model_styles[index] = style;
        Some(style)
    }

    /// The film marks ([`film_marks`]), each at its drawn strength: eased toward the
    /// stock by `1 − exp(−dt / FILM_FADE_S)` per rebuild, with `dt` the frame clock since
    /// the last one. A mark appears from nothing and a grazed-bare one dims out before it
    /// goes. The first rebuild draws every mark at its stock.
    fn place_film(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>) {
        self.ease_film_marks(flora);
        for j in 0..self.film_drawn.len() {
            let (site, d) = self.film_drawn[j];
            let Some(style) = self.new_style(StyleId::Film(film_level(d)), film_style(d)) else {
                break;
            };
            self.place(
                view,
                Cell {
                    x: i64::from(site.x),
                    y: site.y + 1,
                    z: site.z,
                },
                Part::Film(style),
            );
        }
    }

    /// Ease the drawn film strengths one rebuild ([`ease_film`]) on the film's clock.
    fn ease_film_marks(&mut self, flora: FloraView<'_>) {
        let k = self.film_step();
        let marks = film_marks(flora);
        self.film_drawn = ease_film(&self.film_drawn, &marks, k);
    }

    fn film_step(&mut self) -> f32 {
        let now = self.film_clock_now();
        match self.film_clock.replace(now) {
            None => 1.0,
            Some(then) => {
                let dt = now.duration_since(then).as_secs_f32();
                1.0 - (-dt / FILM_FADE_S).exp()
            }
        }
    }

    /// Write one part, letting the stronger claim keep the cell. Wood beats canopy —
    /// a trunk through another stand's crown is a trunk — and a crown beats a sprout/log.
    fn place(&mut self, view: &VoxelView<'_>, cell: Cell, part: Part) {
        if cell.y >= self.height || cell.z >= self.depth {
            return;
        }
        if view.material_at(cell.x, cell.y, cell.z).is_solid() {
            return;
        }
        let i = self.index(cell.x, cell.y, cell.z);
        if let Some(claims) = &mut self.collect {
            claims.push((i as u32, part));
            return;
        }
        let rank = |p: Part| match p {
            Part::None => 0u8,
            Part::Litter(_) | Part::Carrion(_) | Part::Film(_) => 1,
            Part::Sprout(_) => 2,
            Part::Log(_) => 3,
            Part::Crown { .. } => 4,
            Part::Trunk(_) => 5,
        };
        let held = self.grid.get(i);
        if rank(part) >= rank(held) {
            if held == Part::None {
                self.stamped.push(i as u32);
            }
            self.grid.set(i, part);
            if !self.owner.is_empty() {
                self.owner.set(i, self.placing);
            }
        }
    }

    /// Every cell something stands in, as `(x, y, z)` with `x` wrapped, in no particular
    /// order. A cell may hold [`Part::None`] only if a caller placed one.
    pub fn cells(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        let (w, h) = (self.width as usize, self.height as usize);
        self.stamped.iter().map(move |&i| {
            let i = i as usize;
            let (col, y) = (i / h, i % h);
            ((col % w) as u32, y as u32, (col / w) as u32)
        })
    }

    #[inline]
    fn index(&self, x: i64, y: u32, z: u32) -> usize {
        let xw = x.rem_euclid(i64::from(self.width)) as usize;
        (z as usize * self.width as usize + xw) * self.height as usize + y as usize
    }

    /// What stands in a voxel. `x` wraps; a `y` or `z` outside the world is empty.
    #[inline]
    pub fn at(&self, x: i64, y: i64, z: u32) -> Part {
        if y < 0 || y >= i64::from(self.height) || z >= self.depth || self.grid.is_empty() {
            return Part::None;
        }
        self.grid.get(self.index(x, y as u32, z))
    }

    /// The colours a part paints with.
    #[inline]
    pub fn style(&self, part: Part) -> Option<Style> {
        part.style().map(|s| self.styles[usize::from(s)])
    }

    /// Which kind of baked model cell `part` is — trunk, foliage, drape or accent — or
    /// `None` for a glyph, a log or a mark. Only the GPU renderer's textures ask.
    pub fn model_tag(&self, part: Part) -> Option<Tag> {
        self.model_cell(part).map(|(_, tag)| tag)
    }

    /// The species and kind of baked model cell `part` is, or `None` as [`Self::model_tag`].
    pub fn model_cell(&self, part: Part) -> Option<(Species, Tag)> {
        part.style()
            .and_then(|s| self.model_tags.get(usize::from(s)).copied().flatten())
    }

    /// Is the cell beside `(x, y, z)` part of the same canopy? Used for the crown's
    /// silhouette: a disc wants an edge where it ends and no edge inside itself.
    #[inline]
    pub fn crown_continues(&self, part: Part, x: i64, y: u32, z: u32) -> bool {
        part.same_crown(self.at(x, i64::from(y), z))
    }

    /// Whether anything at all is drawn. The presenter skips its per-voxel lookup
    /// entirely on an empty world, which is every frame of a run with no flora.
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }
}

/// One cell a stand occupies. `x` is **unwrapped** — the crown of a stand near the seam
/// reaches past either end of the strip, and [`Stands`] is what wraps it, exactly as the
/// projection wraps a voxel column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub x: i64,
    pub y: u32,
    pub z: u32,
}

/// The cells one stand occupies, with the part each holds.
///
/// Public so a test can state the geometry without a grid or a world in the way. `y` and
/// `z` beyond the world are returned as they are and dropped on placement: clipping at
/// the faces is the grid's job, and a caller reading this wants the stand's shape.
pub fn parts_of(flora: FloraView<'_>, stand: &Stand, style: u16) -> Vec<(Cell, Part)> {
    parts_of_in(flora, stand, style, None)
}

/// [`parts_of`] in a world that wraps in z (`torus_depth`, the depth of a torus, WRAP-RENDER):
/// a crown's rows past either end wrap round it; on a ring (`None`) rows under 0 are dropped
/// and those past the depth are left to the caller to drop, as before.
pub fn parts_of_in(flora: FloraView<'_>, stand: &Stand, style: u16, torus_depth: Option<u32>) -> Vec<(Cell, Part)> {
    let sc = flora.config.species(stand.species);
    let site = stand.site;
    let sx = i64::from(site.x);
    let mut out = Vec::new();

    // A glowcap on dead wood perches on the log (+1 higher base)
    let on_log = stand.species == Species::Glowcap
        && flora
            .ground
            .iter()
            .find(|g| g.site == site)
            .map_or(false, |g| cubarium_session::view_state::detritus_visible(g.dead_wood));
    let base_y = site.y + if on_log { 1 } else { 0 };

    // The interim glowcap glyph is its own shape and not a profile: one stem cell and
    // one cap, on the face or on the log. Unchanged.
    if stand.species == Species::Glowcap {
        let h = crown_height_voxels(sc.crown_height(stand.wood, flora.config.voxel_m));
        let top = if on_log { 2 } else { h };
        for k in 1..top {
            out.push((
                Cell {
                    x: sx,
                    y: base_y + k,
                    z: site.z,
                },
                Part::Trunk(style),
            ));
        }
        if on_log {
            out.push((
                Cell {
                    x: sx,
                    y: base_y + 1,
                    z: site.z,
                },
                Part::Trunk(style),
            ));
        }
        out.push((
            Cell {
                x: sx,
                y: base_y + top,
                z: site.z,
            },
            Part::Crown { style, heart: true },
        ));
        return out;
    }

    // Since the layers package the picture is the **profile**: the trunk cells, then
    // one disc per foliage-bearing layer at that layer's own cell and its own radius,
    // bottom-up. The per-species flourish each glyph already had — bloomcrown's cup,
    // the frond's droop, turf's ragged skyline, the pad's scallop, the cushion's
    // lobes — belongs to the **crown**, so it is applied to the topmost foliage layer
    // and the layers under it are plain discs. On a single-layer species that is the
    // glyph it always drew, cell for cell.
    //
    // Interim glyphs throughout, as `WORKING_POLICY.md`'s art-direction correction
    // requires: nothing here is an art decision.
    let layers = flora.profile_layers(stand);
    let foliage: Vec<&cubarium_voxel_flora::StandLayer> =
        layers.iter().filter(|l| l.kind.bears_foliage()).collect();
    let top_cell = foliage
        .iter()
        .map(|l| l.cell)
        .max()
        .unwrap_or(i64::from(site.y) + 1);
    let stem_to = (top_cell - i64::from(site.y)).max(0) as u32;

    // The stem: every cell under the highest disc, which is what `1..h` always drew,
    // plus whatever a `Trunk` layer claims above or beside it.
    for k in 1..stem_to {
        out.push((
            Cell {
                x: sx,
                y: base_y + k,
                z: site.z,
            },
            Part::Trunk(style),
        ));
    }
    for layer in layers.iter().filter(|l| !l.kind.bears_foliage()) {
        for cell_y in layer.cells.0..=layer.cells.1 {
            let k = (cell_y - i64::from(site.y)).max(0) as u32;
            out.push((
                Cell {
                    x: sx,
                    y: base_y + k,
                    z: site.z,
                },
                Part::Trunk(style),
            ));
        }
    }

    let h = crown_height_voxels(sc.crown_height(stand.wood, flora.config.voxel_m));
    for (i, layer) in foliage.iter().enumerate() {
        let crown = i + 1 == foliage.len();
        let top = base_y + (layer.cell - i64::from(site.y)).max(0) as u32;
        let r = layer.radius_v.max(0.0);
        let r2 = r * r;
        let span = r.floor() as i64;
        let lobe_shift = if stand.id & 1 == 0 { 0.5 } else { -0.5 };
        for dz in -span..=span {
            for dx in -span..=span {
                let dist2 = (dx * dx + dz * dz) as f64;
                if dist2 > r2 {
                    continue;
                }
                let mut z = i64::from(site.z) + dz;
                if let Some(d) = torus_depth {
                    z = z.rem_euclid(i64::from(d.max(1)));
                } else if z < 0 {
                    continue;
                }
                let mut crown_y = top;
                if crown {
                    match stand.species {
                        // A broad rim around a lowered centre reads as a cup from the
                        // side-on view. It never rises beyond the model crown height or
                        // spreads past its cover; small crowns remain a single cap.
                        Species::Bloomcrown => {
                            let inner = (r - 0.85).max(0.45);
                            let notch = h > 1
                                && r >= 1.0
                                && dist2 <= inner * inner
                                && (dx + dz + stand.id as i64).rem_euclid(5) != 0;
                            crown_y = top - u32::from(notch);
                        }
                        // A narrow stalk opens into a broad parasol. Only sparse rim
                        // cells droop, so it keeps a continuous, readable canopy.
                        Species::Umbrellafrond => {
                            let rim = dist2 > (r - 0.75).max(0.5).powi(2);
                            let droops = rim
                                && (dx - dz + stand.id as i64).rem_euclid(3) == 0
                                && top > base_y + 1;
                            crown_y = top - u32::from(droops);
                        }
                        // Low tufts have a ragged skyline, deterministically varied by
                        // the stand identity so growth does not shimmer between frames.
                        Species::Springturf => {
                            let short = dist2 > 0.5
                                && (dx * 3 + dz * 5 + stand.id as i64).rem_euclid(3) == 0;
                            crown_y = top.saturating_sub(u32::from(short)).max(base_y + 1);
                        }
                        // Thin mats keep a broad scalloped outline: omit alternating rim
                        // cells, never interior cells, and retain the model's bounds.
                        Species::Velvetpad => {
                            let rim = dist2 > (r - 0.8).max(0.0).powi(2);
                            if rim && (dx - dz + stand.id as i64).rem_euclid(3) == 0 {
                                continue;
                            }
                        }
                        // Two shallow lobes, stepped at their centres, a compact dome.
                        Species::Stonecushion => {
                            let left = (dx as f64 + lobe_shift).powi(2) + (dz as f64).powi(2);
                            let right = (dx as f64 - lobe_shift).powi(2) + (dz as f64).powi(2);
                            let core = left.min(right);
                            let raised = core < (r * 0.5).max(0.45).powi(2) && h > 1;
                            crown_y = top + u32::from(raised);
                        }
                        Species::Glowcap
                        | Species::Vaulttree
                        | Species::Lanternberry
                        | Species::Siphonreed => {}
                    }
                }
                out.push((
                    Cell {
                        x: sx + dx,
                        y: crown_y,
                        z: z as u32,
                    },
                    Part::Crown {
                        style,
                        // One heart per stand, in the crown: a lower layer's centre is
                        // its own tissue, not the plant's accent.
                        heart: crown && dx == 0 && dz == 0,
                    },
                ));
            }
        }
    }
    out
}

/// WRAP-RENDER: the depth parts wrap round in `view`'s world, a torus's; `None` on a ring.
pub(crate) fn torus_depth(view: &VoxelView<'_>) -> Option<u32> {
    let w = view.config.wrap();
    w.wrap_z.then_some(w.depth)
}

/// Trunk cells for a model crown height in voxels: rounded, and never zero.
pub fn crown_height_voxels(height: f64) -> u32 {
    if !height.is_finite() {
        return 1;
    }
    (height.round().max(1.0) as u32).min(u32::from(u16::MAX))
}

/// The three sRGB hex colours of a species, before fill or wilt move them.
fn palette(species: Species) -> (u32, u32, u32) {
    match species {
        Species::Bloomcrown => (BLOOM_WOOD_SRGB, BLOOM_CROWN_SRGB, BLOOM_HEART_SRGB),
        Species::Umbrellafrond => (FROND_WOOD_SRGB, FROND_CROWN_SRGB, FROND_HEART_SRGB),
        Species::Springturf => (TURF_WOOD_SRGB, TURF_CROWN_SRGB, TURF_HEART_SRGB),
        Species::Stonecushion => (CUSHION_WOOD_SRGB, CUSHION_CROWN_SRGB, CUSHION_HEART_SRGB),
        Species::Velvetpad => (PAD_WOOD_SRGB, PAD_CROWN_SRGB, PAD_HEART_SRGB),
        // Interim, and named so: package N's block above the constants.
        Species::Vaulttree => (
            VAULT_INTERIM_WOOD_SRGB,
            VAULT_INTERIM_CROWN_SRGB,
            VAULT_INTERIM_HEART_SRGB,
        ),
        Species::Lanternberry => (
            LANTERN_INTERIM_WOOD_SRGB,
            LANTERN_INTERIM_CROWN_SRGB,
            LANTERN_INTERIM_HEART_SRGB,
        ),
        Species::Siphonreed => (
            REED_INTERIM_WOOD_SRGB,
            REED_INTERIM_CROWN_SRGB,
            REED_INTERIM_HEART_SRGB,
        ),
        // Interim, and named so: see the block above the constants.
        Species::Glowcap => (
            GLOWCAP_INTERIM_WOOD_SRGB,
            GLOWCAP_INTERIM_CAP_SRGB,
            GLOWCAP_INTERIM_HEART_SRGB,
        ),
    }
}

/// A seed cohort's colours: its species' palette, unmoved. A dormant cohort has no
/// foliage to fill a crown with and no `μ` to wilt by — the sprout mark is drawn in
/// `crown`, so what it says is only which species is waiting there.
pub fn seed_style(species: Species) -> Style {
    let (wood, crown, heart) = palette(species);
    Style {
        wood: srgb_linear(wood),
        crown: srgb_linear(crown),
        heart: srgb_linear(heart),
    }
}

/// One stand's colours: species palette, then crown fill, then wilt.
pub fn style_of(flora: FloraView<'_>, stand: &Stand) -> Style {
    let sc = flora.config.species(stand.species);
    let (wood, crown, heart) = palette(stand.species);
    let (wood, crown, heart) = (srgb_linear(wood), srgb_linear(crown), srgb_linear(heart));

    // Crown fill: `P / P_cap`. A stand that has shed its foliage keeps its structure,
    // so an empty crown leans to the wood colour rather than to black.
    let cap = sc.alpha * stand.wood;
    let fill = if cap > 0.0 {
        (stand.foliage / cap).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let crown = mix(mix(crown, wood, CROWN_BARE), crown, fill);
    let heart = mix(crown, heart, HEART_TINT * fill);

    // Cured (drought dormancy): the crown is drawn in the species' cured colour — straw for
    // the grass — whatever is left of its foliage, its heart a lighter straw, no wilt on
    // top. A species with no cured colour keeps its own palette.
    if stand.cured && sc.cured_srgb != 0 {
        let straw = srgb_linear(sc.cured_srgb);
        return Style {
            wood,
            crown: straw,
            heart: mix(straw, [1.0, 1.0, 1.0], 0.25),
        };
    }
    // Wilt: `μ` is the moisture the model last read, so `1 − μ` is how dry the stand is.
    let wilt = 1.0 - stand.moisture.clamp(0.0, 1.0) as f32;
    Style {
        wood: wilted(wood, wilt),
        crown: wilted(crown, wilt),
        heart: wilted(heart, wilt),
    }
}

/// RF-SWITCH: a dev glyph's colours on the GPU colour table ([`style_of`] at a full crown):
/// the species' palette with the heart tinted at full fill, wilted by `wilt` (0 turgid, 1
/// dry), or the crown in `cured`'s straw (heart a lighter straw, nothing wilted).
pub(crate) fn glyph_style(species: Species, wilt: f32, cured: Option<u32>) -> Style {
    let (wood, crown, heart) = palette(species);
    let (wood, crown, heart) = (srgb_linear(wood), srgb_linear(crown), srgb_linear(heart));
    if let Some(straw) = cured {
        let straw = srgb_linear(straw);
        return Style { wood, crown: straw, heart: mix(straw, [1.0, 1.0, 1.0], 0.25) };
    }
    let heart = mix(crown, heart, HEART_TINT);
    Style { wood: wilted(wood, wilt), crown: wilted(crown, wilt), heart: wilted(heart, wilt) }
}

/// Desaturate toward the colour's own luminance and darken a little: the one change that
/// reads as thirst at four pixels across without inventing a third hue.
pub(crate) fn wilted(c: [f32; 3], wilt: f32) -> [f32; 3] {
    if wilt <= 0.0 {
        return c;
    }
    let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let grey = mix(c, [l, l, l], WILT_DESAT * wilt);
    let k = 1.0 - WILT_DARK * wilt;
    [grey[0] * k, grey[1] * k, grey[2] * k]
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
    use cubarium_voxel_flora::{Command, Flora, FloraConfig, Site, Stage};

    fn world() -> World {
        let mut world = World::empty(Config {
            width: 32,
            height: 16,
            depth: 4,
            ..Config::default()
        });
        for z in 0..4 {
            for x in 0..32 {
                for y in 0..=3 {
                    world.apply(VoxelCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        world
    }

    /// R3-PACKER: the sparse grid reads as the dense one did. A part placed past the x seam
    /// (`x = -1`, `x = width`) is the part at the wrapped column; the world's first and
    /// last cells hold their own; a higher-ranked part replaces a lower one and not the
    /// other way; clearing the stamped cells empties the grid; the owner follows the
    /// placing stand; and a column's crown count is what reading its cells finds.
    #[test]
    fn the_sparse_grid_reads_through_the_seam_and_clears_as_the_dense_grid_did() {
        let world = world();
        let view = world.view();
        let c = view.config;
        let (w, h, d) = (c.width, c.height, c.depth);
        let mut s = Stands::empty(w, h, d);
        s.track_owners();
        let cell = |x: i64, y: u32, z: u32| Cell { x, y, z };
        s.placing = 3;
        s.place(&view, cell(-1, 5, 0), Part::Trunk(1));
        s.place(&view, cell(i64::from(w), 6, 0), Part::Crown { style: 2, heart: false });
        s.place(&view, cell(i64::from(w - 1), h - 1, d - 1), Part::Litter(4));
        s.place(&view, cell(0, h - 1, d - 1), Part::Sprout(5));
        assert_eq!(s.at(i64::from(w - 1), 5, 0), Part::Trunk(1), "x = -1 is the last column");
        assert_eq!(s.at(-1, 5, 0), Part::Trunk(1));
        assert_eq!(s.at(0, 6, 0), Part::Crown { style: 2, heart: false }, "x = width is column 0");
        assert_eq!(s.at(i64::from(2 * w), 6, 0), Part::Crown { style: 2, heart: false });
        assert_eq!(s.at(-1, i64::from(h) - 1, d - 1), Part::Litter(4));
        assert_eq!(s.at(0, i64::from(h) - 1, d - 1), Part::Sprout(5));
        assert_eq!(s.at(1, 6, 0), Part::None, "the seam's neighbour is empty");
        assert_eq!(s.at(0, i64::from(h), 0), Part::None, "above the world is empty");
        assert_eq!(s.at(0, -1, 0), Part::None, "below the world is empty");
        assert_eq!(s.owner(-1, 5, 0), Some(2), "the placing stand, less one");
        assert_eq!(s.owner(1, 5, 0), None);
        // Rank: a crown never overwrites a trunk; a trunk overwrites a crown.
        s.placing = 7;
        s.place(&view, cell(-1, 5, 0), Part::Crown { style: 9, heart: true });
        assert_eq!(s.at(-1, 5, 0), Part::Trunk(1));
        assert_eq!(s.owner(-1, 5, 0), Some(2));
        s.place(&view, cell(0, 6, 0), Part::Trunk(8));
        assert_eq!(s.at(i64::from(w), 6, 0), Part::Trunk(8));
        assert_eq!(s.owner(0, 6, 0), Some(6));
        // The crown count of a column, against reading the column cell by cell.
        s.place(&view, cell(3, 7, 1), Part::Crown { style: 1, heart: false });
        s.place(&view, cell(3, h - 1, 1), Part::Crown { style: 1, heart: true });
        s.place(&view, cell(3, 8, 1), Part::Trunk(1));
        for (x, z) in [(3, 1), (0, 0), (w - 1, 0), (5, 2)] {
            let read = (0..h).filter(|&y| matches!(s.at(i64::from(x), i64::from(y), z), Part::Crown { .. })).count();
            assert_eq!(usize::from(s.crowns_in_column(x, z)), read, "column ({x}, {z})");
        }
        assert_eq!(s.crowns_in_column(3, 1), 2);
        // Every stamped cell back to empty.
        for i in std::mem::take(&mut s.stamped) {
            s.grid.set(i as usize, Part::None);
        }
        for (x, y, z) in [(-1, 5, 0), (0, 6, 0), (3, 7, 1), (0, i64::from(h) - 1, d - 1)] {
            assert_eq!(s.at(x, y, z), Part::None);
        }
        assert_eq!(s.grid.pages_in_use(), 0, "an emptied grid keeps no pages");
    }

    /// A seeded stand becomes a trunk of `round(crown_height)` cells standing on the
    /// support's top face, with its crown disc one cell thick at the trunk's top and
    /// centred on it. The cells are the shade model's crown columns, not a sprite.
    #[test]
    fn a_stand_becomes_a_trunk_of_cells_under_a_horizontal_crown_disc() {
        let world = world();
        let mut flora = Flora::new(FloraConfig::default());
        let sp = Species::Umbrellafrond;
        let wood = flora.config().species(sp).wood_max;
        assert!(flora.apply(
            &world,
            Command::Seed {
                x: 10,
                z: 2,
                species: sp,
                wood
            }
        ));

        let view = world.view();
        let mut stands = Stands::empty(32, 16, 4);
        stands.rebuild(&view, flora.view());

        let sc = flora.config().species(sp);
        let h = crown_height_voxels(sc.crown_height(wood, flora.config().voxel_m));
        // Package L's ladder: a full-grown umbrellafrond is 2 m, eight 0.25 m voxels.
        assert_eq!(h, 8, "umbrellafrond's full crown height is 8 voxels");
        // The support is the soil skyline at y = 3, so the trunk runs y = 4..=11.
        for y in 4..3 + h {
            assert!(
                matches!(stands.at(10, i64::from(y), 2), Part::Trunk(_)),
                "y = {y} must be trunk"
            );
        }
        // The crown's centre replaces the trunk's top cell, and the disc is one cell
        // thick: nothing above it, nothing below it but trunk.
        assert!(
            matches!(
                stands.at(10, i64::from(3 + h), 2),
                Part::Crown { heart: true, .. }
            ),
            "the crown centres on the trunk top"
        );
        assert_eq!(
            stands.at(10, i64::from(4 + h), 2),
            Part::None,
            "the crown is one cell thick"
        );

        // Since the layers package the picture is the **profile**: an adult
        // umbrellafrond is three tiers whose lowest is the widest
        // (`design/organism-anatomy-2026-09-21.md` §3), so the wide disc is no longer
        // at the crown top — the top tier is `r 0.5` of the crown radius and the
        // lowest is the whole of it. That is the shade the ecology is after and the
        // thing the lollipop could not say.
        let r = sc.crown_radius(wood, flora.config().voxel_m);
        assert!(r > 2.0, "the fixture wants a disc wider than one cell: {r}");
        let tiers: Vec<(i64, f64)> = flora
            .view()
            .layers(
                flora
                    .view()
                    .stand_at(Site { x: 10, y: 3, z: 2 })
                    .expect("the frond"),
            )
            .map(|l| (l.cell, l.radius_v))
            .collect();
        assert_eq!(tiers.len(), 3, "three tiers: {tiers:?}");
        assert!(
            tiers[0].1 > tiers[1].1 && tiers[1].1 > tiers[2].1,
            "the lowest tier is the widest: {tiers:?}"
        );
        let (wide_y, wide_r) = tiers[0];
        assert!(wide_r > 2.0, "and it is the whole crown radius: {wide_r}");
        assert!(matches!(
            stands.at(12, wide_y, 2),
            Part::Crown { heart: false, .. }
        ));
        assert!(matches!(
            stands.at(10, wide_y, 0),
            Part::Crown { heart: false, .. }
        ));
        // And it stops: `dx² + dz² > r²` is outside (the widest tier's radius is the
        // ladder's 0.75 m, three cells).
        assert_eq!(
            stands.at(14, wide_y, 2),
            Part::None,
            "the widest tier has an edge"
        );
        // The top tier is narrow, so two cells out at the crown top is empty air.
        assert_eq!(
            stands.at(12, i64::from(3 + h), 2),
            Part::None,
            "the top tier is half the crown radius"
        );

        // `x` wraps with the ring, and the cells above the world's ceiling are dropped
        // rather than folded back in.
        assert_eq!(stands.at(10 + 32, i64::from(4), 2), stands.at(10, 4, 2));
        assert_eq!(stands.at(10, 99, 2), Part::None);
    }

    /// A site holding a seed cohort draws a sprout: one cell just above its support, and
    /// not a block, so the sky above it stays open and what is behind it still shows.
    /// Round 3 moved this glyph off the deleted `Stage::Establishing` and onto the bank.
    ///
    /// The cohort is made the way the model makes them — a donor's paid package — so the
    /// test reads the presenter against the layer's own state and not a hand-built one.
    /// Voxel round 3b: a donor **saves** for one recipient and sends it a whole package,
    /// so at the placeholder `propagule_rate` the first one leaves after 300 s and not on
    /// the first tick. This fixture raises that rate to 3.0 /s so the package is away in
    /// one tick, which is what the presenter is being asked about.
    #[test]
    fn a_site_holding_a_seed_cohort_is_a_single_sprout_cell() {
        let mut world = world();
        let mut config = FloraConfig::default();
        config.bloomcrown.propagule_rate = 3.0;
        let mut flora = Flora::new(config);
        let sp = Species::Bloomcrown;
        let wood = flora.config().species(sp).wood_max;
        assert!(flora.apply(
            &world,
            Command::Seed {
                x: 6,
                z: 1,
                species: sp,
                wood
            }
        ));
        flora.step(&mut world);

        let banks: Vec<Site> = flora
            .view()
            .ground
            .iter()
            .filter(|g| g.seed_species().is_some())
            .map(|g| g.site)
            .collect();
        assert!(
            !banks.is_empty(),
            "one tick of a full-grown donor should have seeded a bank"
        );
        assert!(
            !banks.contains(&Site { x: 6, y: 3, z: 1 }),
            "a donor does not seed itself"
        );

        let view = world.view();
        let mut stands = Stands::empty(32, 16, 4);
        stands.rebuild(&view, flora.view());
        for site in banks {
            let part = stands.at(i64::from(site.x), i64::from(site.y) + 1, site.z);
            assert!(
                matches!(part, Part::Sprout(_)),
                "no sprout at {site:?}: {part:?}"
            );
            assert!(!part.is_block(), "a sprout is a mark, not a block");
            // Two cells up is empty: a bank is one cell and never a stem.
            assert_eq!(
                stands.at(i64::from(site.x), i64::from(site.y) + 2, site.z),
                Part::None
            );
            let style = stands.style(part).expect("a sprout paints");
            assert_eq!(
                style,
                seed_style(Species::Bloomcrown),
                "the bank's own species"
            );
        }
    }

    /// Package SM: the seed mark draws only a **recent** landing or a site **about to
    /// sprout**. A bank that is merely waiting — an old landing, gates not yet passing —
    /// draws nothing, however much seed it holds.
    #[test]
    fn only_a_recent_landing_or_a_site_about_to_sprout_draws_a_seed_mark() {
        use cubarium_voxel_flora::{FloraLedger, Ground, SeedCohort};
        let world = world();
        let config = FloraConfig::default();
        let tick = 100_000u64;
        let recent = (config.seed_mark_recent_s * f64::from(cubarium_voxel::TICK_HZ)) as u64;
        let bank = |x: u32, landed: u64, sprouting: Option<Species>| {
            let mut g = Ground::new(Site { x, y: 3, z: 1 }, 1.0);
            g.seeds.push(SeedCohort {
                species: Species::Bloomcrown,
                organic: 0.05,
                mineral: 0.001,
                bin_start_tick: 0,
            });
            g.last_landing = Some((Species::Bloomcrown, landed));
            g.sprouting = sprouting;
            g
        };
        let ground = vec![
            bank(4, tick - 10, None),               // recent
            bank(8, tick - recent - 1, None),       // waiting
            bank(12, 0, Some(Species::Bloomcrown)), // about to sprout
        ];
        let ledger = FloraLedger::default();
        let fv = FloraView {
            config: &config,
            tick,
            stands: &[],
            ground: &ground,
            ledger: &ledger,
            cover: &cubarium_voxel_flora::Cover::default(),
            cover_journal: None,
            crowns: cubarium_voxel_flora::CrownCache::none(),
            burrs: &[],
            field: cubarium_voxel_flora::GroundCover::none(),
        };
        let view = world.view();
        let mut stands = Stands::empty(32, 16, 4);
        stands.rebuild(&view, fv);
        let at = |x: i64| stands.at(x, 4, 1);
        assert!(matches!(at(4), Part::Sprout(_)), "recent: {:?}", at(4));
        assert_eq!(at(8), Part::None, "a waiting bank draws nothing");
        assert!(
            matches!(at(12), Part::Sprout(_)),
            "about to sprout: {:?}",
            at(12)
        );
    }

    /// Two species' cohorts can share one site now, and the picture has one glyph per
    /// site: the species holding the most organic matter there is the one drawn.
    #[test]
    fn a_shared_bank_draws_the_species_that_holds_the_most() {
        use cubarium_voxel_flora::{Ground, SeedCohort};
        let mut g = Ground::new(Site { x: 1, y: 2, z: 0 }, 0.0);
        assert_eq!(g.seed_species(), None, "an empty bank draws nothing");
        g.seeds.push(SeedCohort {
            species: Species::Bloomcrown,
            organic: 0.01,
            mineral: 0.0002,
            bin_start_tick: 0,
        });
        g.seeds.push(SeedCohort {
            species: Species::Umbrellafrond,
            organic: 0.03,
            mineral: 0.0006,
            bin_start_tick: 0,
        });
        assert_eq!(
            g.seed_species(),
            Some(Species::Umbrellafrond),
            "the larger bank"
        );
        g.seeds[0].organic = 0.05;
        assert_eq!(
            g.seed_species(),
            Some(Species::Bloomcrown),
            "and now the other one"
        );
    }

    /// A cell that terrain has taken is not painted: a stand whose support was buried
    /// does not draw inside rock.
    #[test]
    fn a_buried_cell_holds_no_part() {
        let mut world = world();
        let mut flora = Flora::new(FloraConfig::default());
        let sp = Species::Bloomcrown;
        let wood = flora.config().species(sp).wood_max;
        assert!(flora.apply(
            &world,
            Command::Seed {
                x: 6,
                z: 1,
                species: sp,
                wood
            }
        ));
        world.apply(VoxelCommand::SetMaterial {
            x: 6,
            y: 4,
            z: 1,
            material: Material::Rock,
        });

        let view = world.view();
        let mut stands = Stands::empty(32, 16, 4);
        stands.rebuild(&view, flora.view());
        assert_eq!(
            stands.at(6, 4, 1),
            Part::None,
            "the buried trunk cell is not drawn"
        );
    }

    /// The two species are warm and cool, a bare crown falls back toward its own wood,
    /// and a wilting stand dulls without losing which species it is.
    #[test]
    fn the_palettes_are_warm_and_cool_and_fill_and_wilt_move_them() {
        let flora = Flora::new(FloraConfig::default());
        let make = |sp: Species, foliage: f64, moisture: f64| -> Style {
            let sc = flora.config().species(sp);
            style_of(flora.view(), &{
                let mut stand = Stand {
                    last_step_tick: 0,
                    last_send_tick: None,
                    id: 0,
                    site: Site { x: 0, y: 0, z: 0 },
                    species: sp,
                    stage: Stage::Alive,
                    wood: sc.wood_max,
                    foliage,
                    reserve: 0.0,
                    light: 0.0,
                    moisture,
                    water_m3: 0.0,
                    mineral: 0.0,
                    aeration_stress: 0.0,
                    parcel: 0.0,
                    layer_stock: [0.0; cubarium_voxel_flora::MAX_FOLIAGE_LAYERS],
                    profile_stage: 0,
                    defence: 0.0,
                    nectar: 0.0,
                    fruit: 0.0,
                    fruit_age_s: 0.0,
                    fruit_rest_s: 0.0,
                    crop: cubarium_voxel_flora::Crop::default(),
                    cured: false,
                    dry_s: 0.0,
                    support: None,
                    place: cubarium_voxel_flora::FloraConfig::default().face_layer(sp),
                };
                // A hand-built stand bins its own foliage, as every stand the model
                // makes does.
                stand.bin_layers(flora.config());
                stand
            })
        };
        let full = |sp: Species| {
            let sc = flora.config().species(sp);
            make(sp, sc.alpha * sc.wood_max, 1.0)
        };

        let bloom = full(Species::Bloomcrown);
        let frond = full(Species::Umbrellafrond);
        assert!(
            bloom.crown[0] > bloom.crown[2],
            "bloomcrown is warm: {:?}",
            bloom.crown
        );
        assert!(
            frond.crown[2] > frond.crown[0],
            "umbrellafrond is cool: {:?}",
            frond.crown
        );
        assert!(
            bloom.heart[0] > bloom.crown[0],
            "the bloom heart is the warmer pixel"
        );

        // An empty crown leans to the wood: structure, not a dark canopy.
        let bare = make(Species::Bloomcrown, 0.0, 1.0);
        let d = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).sum::<f32>();
        assert!(
            d(bare.crown, bare.wood) < d(bloom.crown, bloom.wood),
            "a bare crown must sit nearer its own wood"
        );

        // Wilt dulls and darkens, and stops short of grey: the species must survive it.
        let dry = make(Species::Umbrellafrond, frond_cap(&flora), 0.0);
        let sat = |c: [f32; 3]| {
            let (lo, hi) = c
                .iter()
                .fold((f32::MAX, 0.0f32), |(l, h), &v| (l.min(v), h.max(v)));
            hi - lo
        };
        assert!(sat(dry.crown) < sat(frond.crown), "a dry stand is duller");
        assert!(
            sat(dry.crown) > sat(frond.crown) * 0.3,
            "but not grey: {:?}",
            dry.crown
        );
        assert!(
            dry.crown[2] > dry.crown[0],
            "and still cool: {:?}",
            dry.crown
        );
    }

    /// The film easing merge against the map it replaced: marks ease toward their stock,
    /// a gone mark dims and is dropped under half a level, a new mark starts from nothing.
    #[test]
    fn film_easing_matches_the_map_it_replaced() {
        use cubarium_voxel_flora::Site;
        use std::collections::BTreeMap;
        let site = |x| Site { x, y: 3, z: 1 };
        let reference = |drawn: &BTreeMap<Site, f32>, marks: &[FilmMark], k: f32| {
            let mut next = BTreeMap::new();
            for (&s, &d) in drawn {
                if marks.binary_search_by_key(&s, |m| m.site).is_err() {
                    let d = d * (1.0 - k);
                    if d * FILM_LEVELS >= 0.5 {
                        next.insert(s, d);
                    }
                }
            }
            for m in marks {
                let d = if k >= 1.0 {
                    m.strength
                } else {
                    let from = drawn.get(&m.site).copied().unwrap_or(0.0);
                    from + (m.strength - from) * k
                };
                next.insert(m.site, d);
            }
            next
        };
        let mark = |x, strength| FilmMark { site: site(x), strength };
        let rounds: [(&[FilmMark], f32); 5] = [
            (&[mark(2, 0.5), mark(5, 1.0), mark(9, 0.2)], 1.0),
            (&[mark(5, 0.1), mark(7, 0.8)], 0.3),
            (&[mark(1, 0.4), mark(7, 0.8)], 0.3),
            (&[], 0.6),
            (&[mark(5, 1.0)], 0.9),
        ];
        let (mut map, mut vec) = (BTreeMap::new(), Vec::new());
        for (marks, k) in rounds {
            map = reference(&map, marks, k);
            vec = ease_film(&vec, marks, k);
            assert_eq!(vec, map.iter().map(|(&s, &d)| (s, d)).collect::<Vec<_>>());
        }
    }

    fn frond_cap(flora: &Flora) -> f64 {
        let sc = flora.config().species(Species::Umbrellafrond);
        sc.alpha * sc.wood_max
    }

    /// Round 4's three producers: each one stamps **at least one cell** at both ends of its
    /// own size range, its sprout mark is its own, and every one of the five crowns is
    /// distinct from the other four in linear light.
    ///
    /// The three new crowns are one cell tall by design — on package L's ladder they are
    /// 0.125–0.1875 m, which `crown_height_voxels()` rounds to 1 at 0.25 m — so they have **no
    /// trunk at all**: the crown disc sits straight on the ground, which is what a turf, a
    /// cushion and a pad are. That is the case the geometry has to get right, because the
    /// trunk loop is `1..h` and an `h` of 1 runs it zero times.
    #[test]
    fn the_five_palettes_are_distinct_and_the_three_new_crowns_stamp_a_cell() {
        let world = world();
        let flora = Flora::new(FloraConfig::default());

        // Geometry, at `alive_min` and at `wood_max`: one cell or more, always a heart, and
        // never a trunk cell for the three ground-level species.
        for species in [
            Species::Springturf,
            Species::Stonecushion,
            Species::Velvetpad,
        ] {
            let sc = flora.config().species(species);
            for wood in [sc.alive_min, sc.wood_max] {
                let mut stand = Stand {
                    last_step_tick: 0,
                    last_send_tick: None,
                    id: 0,
                    site: Site { x: 10, y: 3, z: 2 },
                    species,
                    stage: Stage::Alive,
                    wood,
                    foliage: sc.alpha * wood,
                    reserve: 0.0,
                    light: 1.0,
                    moisture: 1.0,
                    water_m3: 0.0,
                    mineral: 0.0,
                    aeration_stress: 0.0,
                    parcel: 0.0,
                    layer_stock: [0.0; cubarium_voxel_flora::MAX_FOLIAGE_LAYERS],
                    profile_stage: 0,
                    defence: 0.0,
                    nectar: 0.0,
                    fruit: 0.0,
                    fruit_age_s: 0.0,
                    fruit_rest_s: 0.0,
                    crop: cubarium_voxel_flora::Crop::default(),
                    cured: false,
                    dry_s: 0.0,
                    support: None,
                    place: cubarium_voxel_flora::FloraConfig::default().face_layer(species),
                };
                stand.bin_layers(flora.config());
                let parts = parts_of(flora.view(), &stand, 0);
                assert_eq!(
                    crown_height_voxels(sc.crown_height(wood, flora.config().voxel_m)),
                    1,
                    "{} at wood {wood} is not one cell tall",
                    species.name()
                );
                let trunks = parts
                    .iter()
                    .filter(|(_, p)| matches!(p, Part::Trunk(_)))
                    .count();
                let crowns: Vec<&Cell> = parts
                    .iter()
                    .filter(|(_, p)| matches!(p, Part::Crown { .. }))
                    .map(|(c, _)| c)
                    .collect();
                assert_eq!(
                    trunks,
                    0,
                    "{}: a stemless plant grew a stem",
                    species.name()
                );
                assert!(
                    !crowns.is_empty(),
                    "{} at wood {wood} stamped no cell at all",
                    species.name()
                );
                assert!(
                    crowns.iter().all(|c| c.y == 4),
                    "{}: the crown left the ground: {crowns:?}",
                    species.name()
                );
                assert_eq!(
                    parts
                        .iter()
                        .filter(|(_, p)| matches!(p, Part::Crown { heart: true, .. }))
                        .count(),
                    1,
                    "{}: one heart and no more",
                    species.name()
                );
            }
        }
        // And the shapes at full size, on package L's ladder at 0.25 m: springturf's
        // 0.25 m radius draws the five-cell plus, stonecushion's 0.156 m stays one cell,
        // and the pad's 0.375 m is the broad one — the role's own "low and broad".
        let cells = |species: Species| -> usize {
            let sc = flora.config().species(species);
            let mut stand = Stand {
                last_step_tick: 0,
                last_send_tick: None,
                id: 0,
                site: Site { x: 10, y: 3, z: 2 },
                species,
                stage: Stage::Alive,
                wood: sc.wood_max,
                foliage: sc.alpha * sc.wood_max,
                reserve: 0.0,
                light: 1.0,
                moisture: 1.0,
                water_m3: 0.0,
                mineral: 0.0,
                aeration_stress: 0.0,
                parcel: 0.0,
                layer_stock: [0.0; cubarium_voxel_flora::MAX_FOLIAGE_LAYERS],
                profile_stage: 0,
                defence: 0.0,
                nectar: 0.0,
                fruit: 0.0,
                fruit_age_s: 0.0,
                    fruit_rest_s: 0.0,
                    crop: cubarium_voxel_flora::Crop::default(),
                    cured: false,
                    dry_s: 0.0,
                    support: None,
                    place: cubarium_voxel_flora::FloraConfig::default().face_layer(species),
            };
            stand.bin_layers(flora.config());
            // **Distinct cells**, not parts: since the layers package two layers of one
            // profile may claim the same cell — stonecushion's dome is a wide skirt and
            // a narrow cap, and at this size both round to the first cell over the face
            // — and what this test is about is the silhouette the grid ends up with.
            let parts = parts_of(flora.view(), &stand, 0);
            let mut cells: Vec<(i64, u32, u32)> =
                parts.iter().map(|(c, _)| (c.x, c.y, c.z)).collect();
            cells.sort_unstable();
            cells.dedup();
            cells.len()
        };
        let (turf, cushion, pad) = (
            cells(Species::Springturf),
            cells(Species::Stonecushion),
            cells(Species::Velvetpad),
        );
        assert!(
            turf >= 1 && cushion >= 1 && pad >= 1,
            "turf {turf}, cushion {cushion}, pad {pad}"
        );
        assert!(
            turf > cushion,
            "the turf is wider than the cushion on the ladder: {turf} against {cushion}"
        );
        assert!(
            pad > turf,
            "the pad must be the broad one: {pad} against {turf}"
        );

        // A stand of each species actually reaches the grid, on its own support face:
        // three columns apart since package N, so nine fit on the 32-wide ring.
        let mut flora = Flora::new(FloraConfig::default());
        for (x, species) in Species::ALL.into_iter().enumerate() {
            let sc = flora.config().species(species);
            let wood = sc.wood_max;
            assert!(flora.apply(
                &world,
                Command::Seed {
                    x: x as i64 * 3,
                    z: 1,
                    species,
                    wood
                }
            ));
        }
        let view = world.view();
        let mut stands = Stands::empty(32, 16, 4);
        stands.rebuild(&view, flora.view());
        for (x, species) in Species::ALL.into_iter().enumerate() {
            let part = stands.at(x as i64 * 3, 4, 1);
            assert!(
                part.is_block(),
                "{} stamped nothing at all: {part:?}",
                species.name()
            );
            let style = stands.style(part).expect("it paints");
            assert_eq!(
                style,
                style_of(
                    flora.view(),
                    flora
                        .view()
                        .stands_on(Site {
                            x: x as u32 * 3,
                            y: 3,
                            z: 1
                        })
                        .first()
                        .expect("seeded")
                )
            );
        }

        // The palettes: every pair of the five crowns apart in linear light, and the same
        // for the sprout marks, which are the unmoved palette. The six this test was
        // written over; package N's three carry **interim** dossier colours, which are
        // not a look decision and are not held to this spacing (vaulttree's lobe blue is
        // 0.30 from velvetpad's violet).
        let crowns: Vec<(Species, [f32; 3])> = Species::ALL[..6]
            .iter()
            .copied()
            .map(|s| (s, seed_style(s).crown))
            .collect();
        let dist = |a: [f32; 3], b: [f32; 3]| {
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        };
        let mut closest = f32::MAX;
        for (i, (sa, a)) in crowns.iter().enumerate() {
            for (sb, b) in crowns.iter().skip(i + 1) {
                let d = dist(*a, *b);
                assert!(
                    d > 0.25,
                    "{} and {} are {d} apart in linear light",
                    sa.name(),
                    sb.name()
                );
                closest = closest.min(d);
            }
        }
        // Measured: the closest pair of the five is stonecushion's stone-lilac against
        // velvetpad's violet, at 0.44. Pinned as a floor, not as a value, so a repaint has
        // room to move but not to collapse two species into one colour.
        assert!(
            closest > 0.4,
            "the closest pair of the five is {closest} apart"
        );

        // And the three new ones land where the module doc says: springturf blue-dominant,
        // velvetpad blue-dominant but far darker in green, stonecushion the low-chroma one.
        let chroma = |c: [f32; 3]| {
            let (lo, hi) = c
                .iter()
                .fold((f32::MAX, 0.0f32), |(l, h), &v| (l.min(v), h.max(v)));
            hi - lo
        };
        let turf = seed_style(Species::Springturf).crown;
        let cushion = seed_style(Species::Stonecushion).crown;
        let pad = seed_style(Species::Velvetpad).crown;
        assert!(
            turf[2] > turf[0] && turf[2] > turf[1],
            "springturf is blue: {turf:?}"
        );
        assert!(
            pad[2] > pad[0] && pad[2] > pad[1],
            "velvetpad is violet-blue: {pad:?}"
        );
        assert!(
            turf[1] > pad[1] * 2.0,
            "the cyan and the violet must part in green"
        );
        for other in [
            turf,
            pad,
            seed_style(Species::Bloomcrown).crown,
            seed_style(Species::Umbrellafrond).crown,
        ] {
            assert!(
                chroma(cushion) < chroma(other),
                "stonecushion must be the low-chroma one: {} against {}",
                chroma(cushion),
                chroma(other)
            );
        }
    }

    /// **The glowcap's interim glyph.** One cell at every size — no trunk, one crown cell,
    /// and that cell is the disc's heart, so what a fungus is in the picture is a single
    /// pixel cluster on the face above its support. And one placeholder colour that is
    /// unmistakably not one of the five producers': the nearest of them in linear light is
    /// umbrellafrond's turquoise at **0.70**, against the five's own closest pair
    /// (stonecushion and velvetpad) at 0.45.
    ///
    /// Named interim in the code and pinned here as interim: the art direction of the voxel
    /// world is its own thread, the paused study at 68a8215 is not implemented, and a
    /// follow-up package replaces this glyph with whatever `design/voxel-art-direction.md`
    /// specifies. What this test protects until then is only that a glowcap is *legible as a
    /// sixth thing* and occupies exactly one cell.
    #[test]
    fn the_interim_glowcap_glyph_is_one_cell_in_its_own_placeholder_colour() {
        let world = world();
        let mut flora = Flora::new(FloraConfig::default());
        let sc = flora.config().species(Species::Glowcap).clone();

        // The geometry, at both ends of its size range.
        for wood in [sc.alive_min, sc.wood_max] {
            let mut stand = Stand {
                last_step_tick: 0,
                last_send_tick: None,
                id: 0,
                site: Site { x: 10, y: 3, z: 2 },
                species: Species::Glowcap,
                stage: Stage::Alive,
                wood,
                foliage: sc.alpha * wood,
                reserve: 0.0,
                light: 0.0,
                moisture: 1.0,
                water_m3: 0.0,
                mineral: 0.0,
                aeration_stress: 0.0,
                parcel: 0.0,
                layer_stock: [0.0; cubarium_voxel_flora::MAX_FOLIAGE_LAYERS],
                profile_stage: 0,
                defence: 0.0,
                nectar: 0.0,
                fruit: 0.0,
                fruit_age_s: 0.0,
                    fruit_rest_s: 0.0,
                    crop: cubarium_voxel_flora::Crop::default(),
                    cured: false,
                    dry_s: 0.0,
                    support: None,
                    place: cubarium_voxel_flora::FloraConfig::default().face_layer(Species::Glowcap),
            };
            stand.bin_layers(flora.config());
            let parts = parts_of(flora.view(), &stand, 0);
            assert_eq!(
                parts.len(),
                1,
                "a glowcap at wood {wood} is not one cell: {parts:?}"
            );
            assert_eq!(
                parts[0].0,
                Cell { x: 10, y: 4, z: 2 },
                "not on its support's own face"
            );
            assert_eq!(
                parts[0].1,
                Part::Crown {
                    style: 0,
                    heart: true
                },
                "{parts:?}"
            );
            assert_eq!(
                crown_height_voxels(sc.crown_height(wood, flora.config().voxel_m)),
                1
            );
        }

        // And on the grid, through the whole presenter path.
        assert!(flora.apply(
            &world,
            Command::Seed {
                x: 7,
                z: 1,
                species: Species::Glowcap,
                wood: sc.wood_max
            }
        ));
        let view = world.view();
        let mut stands = Stands::empty(32, 16, 4);
        stands.rebuild(&view, flora.view());
        let part = stands.at(7, 4, 1);
        assert!(part.is_block(), "the cap stamped nothing: {part:?}");
        assert_eq!(
            stands.at(7, 5, 1),
            Part::None,
            "a cap is one cell and never a stem"
        );
        let style = stands.style(part).expect("it paints");
        let standing = flora
            .view()
            .fungus_at(Site { x: 7, y: 3, z: 1 })
            .expect("seeded");
        assert_eq!(
            style,
            style_of(flora.view(), standing),
            "the cell paints its own stand"
        );
        // A founder is planted with `moisture` 0 until its first tick, so the *drawn*
        // colour is the interim cap wilted; the palette entry itself is the constant, which
        // is what `seed_style` reads and what the distance below is measured on.
        assert_eq!(
            seed_style(Species::Glowcap).crown,
            srgb_linear(GLOWCAP_INTERIM_CAP_SRGB)
        );

        // Distinct from all five producers' crowns in linear light, with room to spare.
        let dist = |a: [f32; 3], b: [f32; 3]| {
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        };
        let cap = seed_style(Species::Glowcap).crown;
        let mut nearest = f32::MAX;
        for species in Species::ALL {
            if species == Species::Glowcap {
                continue;
            }
            let d = dist(cap, seed_style(species).crown);
            assert!(d > 0.4, "the interim cap is {d} from {}", species.name());
            nearest = nearest.min(d);
        }
        assert!(
            nearest > 0.6,
            "the nearest producer crown is {nearest} away"
        );
    }

    // --- RENDER-UNDER: the plant beneath drawn in front of the top plant's trunk ----

    /// A one-step, one-variant plant model of these `(offset, tag)` cells.
    fn one_step(cells: &[([i32; 3], Tag)]) -> model::PlantModel {
        model::PlantModel {
            steps: vec![model::PlantStep {
                height_m: 1.0,
                radius_m: 1.0,
                variants: vec![
                    cells
                        .iter()
                        .map(|&(offset, tag)| ModelCell { offset, material: 0, tag })
                        .collect(),
                ],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// A tree whose trunk fills its anchor cell, the cell behind it and two above, and a
    /// cover of three cells: one beside the trunk, two inside it. Foliage layers past the
    /// stand's own read full, so nothing is thinned.
    fn under_lib() -> ModelLibrary {
        let leaf = Tag::Foliage(MAX_FOLIAGE_LAYERS as u8);
        let mut lib = ModelLibrary::default();
        lib.insert_plant(
            Species::Vaulttree,
            one_step(&[
                ([0, 0, 0], Tag::Trunk),
                ([0, 0, 1], Tag::Trunk),
                ([0, 1, 0], Tag::Trunk),
                ([0, 2, 0], Tag::Trunk),
            ]),
        );
        lib.insert_plant(
            Species::Springturf,
            one_step(&[([0, 0, 0], leaf), ([1, 0, 0], leaf), ([0, 0, 1], leaf)]),
        );
        lib
    }

    fn tree(flora: &mut Flora, world: &World, x: i64) {
        let wood = flora.config().species(Species::Vaulttree).wood_max;
        assert!(flora.apply(world, Command::Seed { x, z: 2, species: Species::Vaulttree, wood }));
    }

    /// The grid of `flora`'s stands, drawn unturned so the hand-placed cells below are
    /// where the assertions name them; [`a_cover_follows_the_turned_trunk_over_it`] turns.
    fn grid(lib: &ModelLibrary, world: &World, flora: &Flora, incremental: bool) -> Stands {
        let mut stands = Stands::empty(32, 16, 4);
        stands.set_plant_turn(false);
        stands.set_incremental(incremental);
        stands.rebuild_with(&world.view(), flora.view(), lib);
        stands
    }

    /// **DIG-512**: a dig through the rock that clipped a stand's model, told to the
    /// change-only rebuild ([`Stands::terrain_flipped`]), draws the cell it uncovers as the
    /// full rebuild of the dug terrain does, every cell of the grid alike; untold, the
    /// change-only rebuild keeps its clipped stamp (what the notice is for). Rock put back
    /// clips it again the same way.
    #[test]
    fn a_dig_the_stands_are_told_of_restamps_the_stand_it_uncovers() {
        let lib = under_lib();
        let mut world = world();
        let mut flora = Flora::new(FloraConfig::default());
        tree(&mut flora, &world, 10);
        let set = |w: &mut World, material| {
            w.apply(VoxelCommand::SetMaterial { x: 10, y: 5, z: 2, material });
        };
        let kind = |s: &Stands, x: i64, y: i64, z: u32| std::mem::discriminant(&s.at(x, y, z));
        let same_as_full = |told: &Stands, world: &World, what: &str| {
            let full = grid(&lib, world, &flora, false);
            for z in 0..4 {
                for y in 0..16 {
                    for x in 0..32 {
                        assert_eq!(kind(told, x, y, z), kind(&full, x, y, z), "{what}: ({x}, {y}, {z})");
                    }
                }
            }
        };
        set(&mut world, Material::Rock);
        let incremental = || {
            let mut s = Stands::empty(32, 16, 4);
            s.set_plant_turn(false);
            s.set_incremental(true);
            s
        };
        let (mut told, mut untold) = (incremental(), incremental());
        told.rebuild_with(&world.view(), flora.view(), &lib);
        untold.rebuild_with(&world.view(), flora.view(), &lib);
        assert_eq!(told.at(10, 5, 2), Part::None, "fixture: the rock clips the trunk");
        assert!(matches!(told.at(10, 6, 2), Part::Trunk(_)), "fixture: the trunk above the rock stands");

        set(&mut world, Material::Air);
        told.terrain_flipped([(10, 5, 2)]);
        told.rebuild_with(&world.view(), flora.view(), &lib);
        untold.rebuild_with(&world.view(), flora.view(), &lib);
        assert!(matches!(told.at(10, 5, 2), Part::Trunk(_)), "the dug cell is the trunk's again");
        same_as_full(&told, &world, "dug");
        assert_eq!(untold.at(10, 5, 2), Part::None, "fixture: untold, the clipped stamp is kept");

        set(&mut world, Material::Rock);
        told.terrain_flipped([(10, 5, 2)]);
        told.rebuild_with(&world.view(), flora.view(), &lib);
        assert_eq!(told.at(10, 5, 2), Part::None, "rock put back clips it again");
        same_as_full(&told, &world, "filled");
    }

    /// A cover beneath a tree on its face draws the cells the trunk holds in the first
    /// cell in front of it (toward the camera, `z − 1`), once; the trunk's own cells
    /// are the trunk exactly as with no cover; a cell beside the trunk stays put. The
    /// change-only rebuild draws the same.
    #[test]
    fn a_cover_beneath_a_trunk_is_drawn_in_front_of_it() {
        let (world, lib) = (world(), under_lib());
        let mut bare = Flora::new(FloraConfig::default());
        tree(&mut bare, &world, 10);
        let mut shared = Flora::new(FloraConfig::default());
        tree(&mut shared, &world, 10);
        let turf = shared.config().species(Species::Springturf).wood_max;
        let site = Site { x: 10, y: 3, z: 2 };
        assert!(shared.apply(&world, Command::SeedBeneath { site, species: Species::Springturf, wood: turf }));
        assert!(shared.view().understorey_at(site).is_some(), "the turf is beneath");

        let before = grid(&lib, &world, &bare, false);
        for incremental in [false, true] {
            let after = grid(&lib, &world, &shared, incremental);
            for (x, y, z) in [(10, 4, 2), (10, 4, 3), (10, 5, 2), (10, 6, 2)] {
                assert!(matches!(after.at(x, y, z), Part::Trunk(_)), "trunk at {x},{y},{z}");
                assert_eq!(after.at(x, y, z), before.at(x, y, z), "the trunk is unchanged");
            }
            assert!(matches!(after.at(10, 4, 1), Part::Crown { .. }), "the cover in front");
            assert!(matches!(after.at(11, 4, 2), Part::Crown { .. }), "the cell beside stays");
            assert_eq!(before.at(10, 4, 1), Part::None);
            let cover = after
                .cells()
                .filter(|&(x, y, z)| matches!(after.at(i64::from(x), i64::from(y), z), Part::Crown { .. }))
                .count();
            assert_eq!(cover, 2, "two cover cells: the one moved in front and the one beside");
        }
    }

    /// A face without a plant beneath stamps as before: a cover on its **own** face whose
    /// cell falls in a neighbour's trunk is hidden by it, not moved.
    #[test]
    fn a_cover_on_its_own_face_is_not_moved() {
        let (world, lib) = (world(), under_lib());
        let mut flora = Flora::new(FloraConfig::default());
        tree(&mut flora, &world, 10);
        let turf = flora.config().species(Species::Springturf).wood_max;
        // Its cell (0, 0, 1) is (9, 4, 3), its (1, 0, 0) is (10, 4, 2): both trunk.
        assert!(flora.apply(&world, Command::Seed { x: 9, z: 2, species: Species::Springturf, wood: turf }));
        let stands = grid(&lib, &world, &flora, false);
        assert!(matches!(stands.at(10, 4, 2), Part::Trunk(_)));
        assert!(matches!(stands.at(9, 4, 2), Part::Crown { .. }));
        assert!(matches!(stands.at(9, 4, 3), Part::Crown { .. }));
        assert_eq!(stands.at(10, 4, 1), Part::None, "nothing drawn in front of the trunk");
    }

    /// A cell both plants of one face claim at the same rank holds what the full rebuild
    /// leaves there, the plant it places last (`FloraView::stands` order: the plant beneath
    /// after the top one), in the change-only rebuild too; and when the two swap places,
    /// the change-only rebuild follows the swap even where neither plant's cells moved.
    #[test]
    fn a_cell_both_plants_of_a_face_claim_resolves_as_the_full_rebuild() {
        let leaf = Tag::Foliage(MAX_FOLIAGE_LAYERS as u8);
        let mut lib = ModelLibrary::default();
        // The tree's leaf is its last claim and the cover's its first, so a tie broken by
        // claim order and not by place would pick the tree.
        lib.insert_plant(
            Species::Vaulttree,
            one_step(&[
                ([0, 0, 0], Tag::Trunk),
                ([0, 1, 0], Tag::Trunk),
                ([0, 2, 0], Tag::Trunk),
                ([1, 0, 0], leaf),
            ]),
        );
        lib.insert_plant(Species::Springturf, one_step(&[([1, 0, 0], leaf)]));
        let world = world();
        let mut flora = Flora::new(FloraConfig::default());
        tree(&mut flora, &world, 10);
        let turf = flora.config().species(Species::Springturf).wood_max;
        let site = Site { x: 10, y: 3, z: 2 };
        assert!(flora.apply(&world, Command::SeedBeneath { site, species: Species::Springturf, wood: turf }));
        let species_at = |s: &Stands| s.model_cell(s.at(11, 4, 2)).map(|(sp, _)| sp);

        let full = grid(&lib, &world, &flora, false);
        let beneath = flora.view().understorey_at(site).expect("the turf is beneath").species;
        assert_eq!(species_at(&full), Some(beneath), "the full rebuild leaves the plant placed last");
        let mut delta = grid(&lib, &world, &flora, true);
        assert_eq!(species_at(&delta), species_at(&full), "the change-only rebuild agrees");

        // The two swap places on their face (as `settle_places` does by crown height).
        let mut swapped = flora.view().stands.to_vec();
        for s in swapped.iter_mut().filter(|s| s.site == site) {
            s.place = match s.place {
                FaceLayer::Plant => FaceLayer::Under,
                FaceLayer::Under => FaceLayer::Plant,
                f => f,
            };
        }
        swapped.sort_by_key(|s| (s.site, s.place));
        let view = FloraView { stands: &swapped, ..flora.view() };
        let mut full = Stands::empty(32, 16, 4);
        full.set_plant_turn(false);
        full.rebuild_with(&world.view(), view, &lib);
        let now_beneath = view.understorey_at(site).expect("the tree is beneath").species;
        assert_ne!(now_beneath, beneath);
        assert_eq!(species_at(&full), Some(now_beneath), "the full rebuild follows the swap");
        delta.rebuild_with(&world.view(), view, &lib);
        assert_eq!(species_at(&delta), species_at(&full), "the change-only rebuild follows the swap");
    }

    // --- PLANT-TURN: each stand's model turned by its quarter -------------------------

    /// The grid as `(cell, part)` in cell order.
    fn snapshot(stands: &Stands) -> Vec<((u32, u32, u32), Part)> {
        stands
            .cells()
            .map(|(x, y, z)| ((x, y, z), stands.at(i64::from(x), i64::from(y), z)))
            .collect()
    }

    /// A stand's quarter is a pure function of its id: the presenter draws each tree at
    /// [`model::plant_quarter`] of its id, with its foot on its anchor, the same frame
    /// after frame and in a presenter built afresh.
    #[test]
    fn a_stands_quarter_is_a_pure_function_of_its_id() {
        let (world, lib) = (world(), under_lib());
        let mut flora = Flora::new(FloraConfig::default());
        for x in [3, 9, 15, 21, 27] {
            tree(&mut flora, &world, x);
        }
        let draw = |stands: &mut Stands| stands.rebuild_with(&world.view(), flora.view(), &lib);
        let mut a = Stands::empty(32, 16, 4);
        draw(&mut a);
        let first = snapshot(&a);
        for _ in 0..3 {
            draw(&mut a);
            assert_eq!(snapshot(&a), first, "the same drawing frame after frame");
        }
        let mut b = Stands::empty(32, 16, 4);
        draw(&mut b);
        assert_eq!(snapshot(&b), first, "the same drawing from a rebuilt presenter");

        let stands = flora.view().stands;
        assert_eq!(stands.len(), 5);
        for stand in stands {
            let q = model::plant_quarter(stand.id);
            let (x, y, z) = (i64::from(stand.site.x), i64::from(stand.site.y) + 1, stand.site.z);
            assert!(matches!(a.at(x, y, z), Part::Trunk(_)), "the foot on its anchor");
            // The trunk's one cell off the column, `(0, 0, 1)`, goes where the quarter says
            // and nowhere else.
            for k in 0..4u8 {
                let (dx, dz) = model::turn(k, 0, 1);
                let cell = a.at(x + i64::from(dx), y, (i64::from(z) + i64::from(dz)) as u32);
                assert_eq!(matches!(cell, Part::Trunk(_)), k == q, "stand {} quarter {q}, probe {k}", stand.id);
            }
        }
    }

    /// The plant beneath reads the trunk over it at the **top** plant's quarter: with
    /// turning on, the top plant's trunk is drawn exactly as with no cover, in the full
    /// and the change-only rebuild.
    #[test]
    fn a_cover_follows_the_turned_trunk_over_it() {
        let (world, lib) = (world(), under_lib());
        let turned = |flora: &Flora, incremental: bool| {
            let mut stands = Stands::empty(32, 16, 4);
            stands.set_incremental(incremental);
            stands.rebuild_with(&world.view(), flora.view(), &lib);
            stands
        };
        let mut bare = Flora::new(FloraConfig::default());
        tree(&mut bare, &world, 10);
        let mut shared = Flora::new(FloraConfig::default());
        tree(&mut shared, &world, 10);
        let turf = shared.config().species(Species::Springturf).wood_max;
        let site = Site { x: 10, y: 3, z: 2 };
        assert!(shared.apply(&world, Command::SeedBeneath { site, species: Species::Springturf, wood: turf }));
        for incremental in [false, true] {
            let before = turned(&bare, incremental);
            let after = turned(&shared, incremental);
            let trunk: Vec<_> = before
                .cells()
                .filter(|&(x, y, z)| matches!(before.at(i64::from(x), i64::from(y), z), Part::Trunk(_)))
                .collect();
            assert_eq!(trunk.len(), 4, "the whole trunk is drawn");
            for (x, y, z) in trunk {
                let (x, y) = (i64::from(x), i64::from(y));
                assert_eq!(after.at(x, y, z), before.at(x, y, z), "the trunk is unchanged at {x},{y},{z}");
            }
        }
    }
}

/// DIG-512-TESTS: the change-only rebuild told of terrain edits against the full rebuild.
#[cfg(test)]
#[path = "stand_dig_tests.rs"]
mod dig_tests;

/// GLOWCAP-3-DRAW: a saprotroph drawn by its caps; a capless one not at all.
#[cfg(test)]
#[path = "stand_capdraw_tests.rs"]
mod capdraw_tests;

/// R3-PACKER-TESTS: the sparse grid's parts and owners through plants and removals.
#[cfg(test)]
#[path = "stand_r3_tests.rs"]
mod r3_tests;

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Stands {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.grid.heap_bytes(r, &child(path, "grid"));
        r.vec(&child(path, "stamped"), &self.stamped);
        r.vec(&child(path, "styles"), &self.styles);
        r.vec(&child(path, "model_styles"), &self.model_styles);
        r.vec(&child(path, "model_tags"), &self.model_tags);
        self.owner.heap_bytes(r, &child(path, "owner"));
        r.vec(&child(path, "stand_ids"), &self.stand_ids);
        r.vec(&child(path, "emits"), &self.emits);
        r.vec(&child(path, "film_drawn"), &self.film_drawn);
        crate::memory::map(
            r,
            &child(path, "foliage.payload_lower_bound"),
            &self.foliage,
        );
        self.inc.heap_bytes(r, &child(path, "inc"));
        if let Some(v) = &self.cover_override {
            r.vec(&child(path, "cover_override"), v);
        }
        if let Some(v) = &self.collect {
            r.vec(&child(path, "collect"), v);
        }
    }
}

/// PICK-STAND: the stand a drawn cell names, and the session's brush fed a crown pick.
#[cfg(test)]
#[path = "stand_pick_tests.rs"]
mod pick_tests;

#[cfg(test)]
#[path = "stand_vine_independent_tests.rs"]
mod vine_independent_tests;
