//! Turning a [`FaunaView`]'s animals into voxels the presenter can draw, from baked
//! models when supplied or procedural glyphs as a fallback.
//!
//! # Models, glyphs and poses
//!
//! [`model_cells`] selects baked geometry for the animal's founder and growth stage;
//! without a model, [`cells_of_local`] builds its glyph on the support face. The grid,
//! part/style path and presenter hook serve both.
//!
//! Heading places the body, and sleep, idle and hunker poses ease between ticks.
//! [`Animals::advance_poses`] also tracks feeding aim and meal flashes.
//!
//! # Why an occupancy grid, again
//!
//! The same reason [`super::stand`] builds one: the presenter has no depth buffer, it
//! paints slabs far to near, and that traversal *is* the depth test. A body drawn as one
//! sprite would be wholly in front of or wholly behind everything in the two slabs it
//! spans, and a 2-deep block spans two. Decomposed into voxels, each cell is painted where
//! a solid block at its own `(x, y, z)` would be, so nearer terrain hides the animal and
//! the animal hides farther terrain, for free.
//!
//! The grid is built and read exactly like the plants': one [`AnimalPart`] per voxel over
//! `(z, x, y)`, one [`Style`] per animal, and the presenter reads it per voxel inside its
//! one traversal. An animal is stamped **after** the plant in its cell and before the
//! water, so a grazer standing in a turf covers the turf and a grazer standing in a pool
//! is submerged under the water's blend.

use cubarium_gpu::voxel::{HeadMove, PoseEntry};
use cubarium_voxel::VoxelView;
use cubarium_voxel_fauna::{Animal, DT, FaunaConfig, FaunaView, Founder, Species, State, StrikePhase};
use rustc_hash::FxHashMap;

use crate::present::srgb_linear;

use super::appearance::{self, GlyphId};
use super::colours;
use super::model::{self, ModelCell, ModelLibrary, Tag};
use super::hunker;
use super::idle;
use super::remains_look::RemainsLook;
use super::sparse::SparseGrid;
use super::sleep;
use super::stand::{Cell, Style, wilted};

/// How many rows a rider is drawn above its own site: its host's drawn height in cells
/// (a founder host's body height rounded up, the interim block's one row otherwise).
/// `None` when the host is not in the view.
pub(super) fn rider_lift(fauna: &FaunaView<'_>, host: u64, voxel_m: f64) -> Option<u32> {
    let host = fauna.animal(host)?;
    let Some(founder) = host.founder else {
        return Some(1);
    };
    if !(voxel_m > 0.0) {
        return None;
    }
    let height = fauna.config.founder(founder).body_at(host.body).height_m;
    Some(((height / voxel_m).ceil() as u32).max(1))
}

/// The cells of `animal`'s founder model for its mode ([`ModelLibrary::animal_in_mode`]) at
/// its body's length, if the library has one.
pub(super) fn model_cells<'l>(
    lib: &'l ModelLibrary,
    config: &FaunaConfig,
    animal: &Animal,
) -> Option<&'l [ModelCell]> {
    let founder = animal.founder?;
    let length = config.founder(founder).body_at(animal.body).length_m;
    // The model for the body's mode (F3: the seedporter's poses), else its one model.
    lib.animal_in_mode(founder, animal.mobility.mode)?.select(length)
}

/// The cells of `animal`'s baked hunker ([`model::hunker_model`]) in the bin of its body's
/// length (the same bin as its standing model's: the hunker is baked in the founder's
/// bins), if the library has one.
pub(super) fn hunker_cells<'l>(
    lib: &'l ModelLibrary,
    config: &FaunaConfig,
    animal: &Animal,
) -> Option<&'l [ModelCell]> {
    let founder = animal.founder?;
    let length = config.founder(founder).body_at(animal.body).length_m;
    lib.specimen(model::hunker_model(founder)?)?.select(length)
}

/// The cells of `animal`'s baked rider model ([`model::rider_model`]) while it rides a
/// host: one bin, one size from hatching to drop-off. `None` for a body not riding, a
/// lineage with no rider model, or a library without it.
pub(super) fn rider_cells<'l>(lib: &'l ModelLibrary, animal: &Animal) -> Option<&'l [ModelCell]> {
    animal.attached?;
    lib.specimen(model::rider_model(animal.founder?)?)?.select(f64::INFINITY)
}

/// What a model body is posed by this rebuild: its sleep, idle and hunker weights (each
/// with its rate), and its baked hunker while it hunkers.
#[derive(Clone, Copy, Default)]
struct Poses<'l> {
    asleep: Option<(f32, f32)>,
    idling: Option<(f32, f32)>,
    hunkering: Option<(f32, f32)>,
    toward: Option<&'l [ModelCell]>,
}

/// The unit `(dx, dz)` from a climbing body's column into the face it is on: the wall
/// ahead on the way up, the cliff it hangs from (behind the way it walked) on the way
/// down.
pub use cubarium_session::view_state::wall_toward;

/// The interim body colour: a placeholder, and chosen to look like one.
///
/// The five plants own magenta, turquoise, cyan, stone-lilac and violet
/// (`super::stand`), and the strata own indigo and deep violet, so a chartreuse green is
/// the one thing in the picture that can be **nothing but** the placeholder it is. It is
/// not a proposal: see this module's header.
pub const INTERIM_ANIMAL_SRGB: u32 = 0x00A8_FF3C;

/// Littershredder (detritivore crawler) palette:
pub const LITTERSHREDDER_BODY_SRGB: u32 = 0x0025_2B58;
pub const LITTERSHREDDER_RIM_SRGB: u32 = 0x003E_4E7A;
pub const LITTERSHREDDER_FEELER_SRGB: u32 = 0x0042_C5F8;

/// Frondgrazer (browser) palette:
pub const FRONDGRAZER_BODY_SRGB: u32 = 0x001E_2248;
pub const FRONDGRAZER_HEAD_SRGB: u32 = 0x0042_4E88;
pub const FRONDGRAZER_EYE_SRGB: u32 = 0x00D0_F4FF;

/// Interaction accents. The cropping flash is the colour an eating animal's accent leans
/// toward, by at most `VoxelConfig::meal_flash` ([`MEAL_FLASH_DEFAULT`]).
pub const ANIMAL_CROPPING_FLASH_SRGB: u32 = 0x00FF_9B50;

/// `VoxelConfig::meal_flash` by default: how far an eating animal's accent leans toward
/// its flash colour at the height of the flash, `0..=1`. Subtle: a warm tint on the eye
/// or sense patch, not a light.
pub const MEAL_FLASH_DEFAULT: f32 = 0.2;

/// Seconds the meal flash takes to ease in once an animal starts cropping, and to ease out
/// once it stops. Presentation only.
pub const MEAL_FLASH_FADE_S: f64 = 0.6;

/// Steps of the flash's eased weight that model styles are keyed by: fine enough that one
/// step at full strength moves the accent by `meal_flash / FLASH_LEVELS` of the way.
const FLASH_LEVELS: u8 = 8;
pub const ANIMAL_STARVING_BODY_SRGB: u32 = 0x0028_2834;

/// Lanternjaw (ambush carnivore) interim palette — stage-1 looks, no taste call; its body
/// plan is open (`design/predation-and-flight-2026-09-28.md` §5): a dark teal box, an ember
/// jaw, and the lit lure's one warm emissive voxel at the tail tip.
pub const LANTERNJAW_BODY_SRGB: u32 = 0x0014_2A2E;
pub const LANTERNJAW_BACK_SRGB: u32 = 0x0030_5A58;
pub const LANTERNJAW_JAW_SRGB: u32 = 0x00FF_5A3C;
pub const LANTERNJAW_LURE_SRGB: u32 = 0x00FF_E27A;
/// A carcass is its body's colour at this brightness, lying flat.
pub const CARCASS_DARKEN: f32 = 0.35;
/// How many cells a carcass's footprint follows the ground up or down from its site's
/// support: each cell lies on its own column's ground within this band.
pub const CARCASS_DRAPE: u32 = 3;
/// Remains (below 30 % of the body, §2.5): one small pale glyph.
pub const REMAINS_SRGB: u32 = 0x00D8_D0C0;
/// A wounded body takes the starving tint at half strength (the brief's item 11).
pub const WOUNDED_TINT: f32 = 0.5 * STARVING_TINT;

/// How far, in voxels, the interim block reaches from the animal's own column: one, in `x`
/// and in `z`, for the 2×1×2 body the brief asks for. The cell it stands in is the void
/// directly above its support face.
pub const INTERIM_SPAN: i64 = 1;

/// What a voxel holds of an animal, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimalPart {
    /// No animal here.
    None,
    /// One cell of an interim body block.
    Interim(u16),
    /// An articulated body cell.
    Body {
        style: u16,
        head: bool,
        facing_right: bool,
    },
    /// An articulated head cell.
    Head { style: u16, facing_right: bool },
    /// One cell of a baked voxel model ([`crate::voxel::model`]): a plain lit block in
    /// its palette material.
    Model(u16),
}

impl AnimalPart {
    /// Does this part fill its voxel's faces?
    pub fn is_block(self) -> bool {
        matches!(
            self,
            AnimalPart::Interim(_)
                | AnimalPart::Body { .. }
                | AnimalPart::Head { .. }
                | AnimalPart::Model(_)
        )
    }

    /// The style this part paints with, if it paints at all.
    pub fn style(self) -> Option<u16> {
        match self {
            AnimalPart::None => None,
            AnimalPart::Interim(s)
            | AnimalPart::Body { style: s, .. }
            | AnimalPart::Head { style: s, .. }
            | AnimalPart::Model(s) => Some(s),
        }
    }

    /// The resolved, backend-neutral face glyph for this occupied voxel.
    pub fn glyph(self) -> GlyphId {
        appearance::animal_glyph(self)
    }
}

/// One animal's colours this frame. The interim glyph is one flat colour, so all three
/// channels of the plants' [`Style`] carry it: the presenter paints the body from `wood`
/// and the shared type is what lets an animal ride the same part/style path a plant does.
pub fn interim_style(species: Species) -> Style {
    let c = srgb_linear(match species {
        Species::Frondgrazer => INTERIM_ANIMAL_SRGB,
    });
    Style {
        wood: c,
        crown: c,
        heart: c,
    }
}

/// Everything a model cell's colours depend on, as a dense index for the per-rebuild
/// cache.
#[derive(Clone, Copy)]
struct AnimalKey {
    founder: Founder,
    material: u8,
    band: u8,
    accent: bool,
    /// The body's condition, eased ([`Animals::condition_level`]): 0 well,
    /// [`COND_LEVELS`] / 2 wounded, [`COND_LEVELS`] starving.
    cond: u8,
    /// The meal flash's eased weight in [`FLASH_LEVELS`] steps, 0 for none.
    flash: u8,
}

impl AnimalKey {
    const MATERIALS: usize = model::PALETTE.len();
    const FLASHES: usize = FLASH_LEVELS as usize + 1;
    const CONDS: usize = COND_LEVELS as usize + 1;
    const COUNT: usize =
        Founder::COUNT * Self::MATERIALS * colours::BANDS as usize * 2 * Self::CONDS * Self::FLASHES;

    fn index(self) -> usize {
        let founder = self.founder.index();
        let material = usize::from(self.material).min(Self::MATERIALS - 1);
        let mut i = founder * Self::MATERIALS + material;
        i = i * colours::BANDS as usize + usize::from(self.band.min(colours::BANDS - 1));
        i = i * 2 + usize::from(self.accent);
        i = i * Self::CONDS + usize::from(self.cond.min(COND_LEVELS));
        i * Self::FLASHES + usize::from(self.flash.min(FLASH_LEVELS))
    }
}

/// Whether an animal shows as starving: reserve empty and body under 0.015 (D3's
/// starving flag).
pub use cubarium_session::view_state::is_starving;

/// Whether an animal shows as wounded (predation §2.4): any wound it has not healed.
pub fn is_wounded(animal: &Animal) -> bool {
    animal.wound > 0.0
}

/// GLOW-EASE round 3: the condition an animal's colours show, as one number: 0 well,
/// 0.5 wounded (the starving tint at half strength), 1 starving (the full tint and the
/// starved accent). Its colours are continuous in it, so a body that starts or stops
/// starving, or is wounded or heals, eases between them ([`Animals::condition_of`])
/// instead of switching in one tick.
pub fn condition(animal: &Animal) -> f32 {
    if is_starving(animal) {
        1.0
    } else if is_wounded(animal) {
        0.5
    } else {
        0.0
    }
}

/// Steps of the eased condition that voxel styles are keyed by: at 32 a step moves a
/// starving body's colours by 1/16 of the way from wounded to starved.
pub const COND_LEVELS: u8 = 32;

/// `a` to `b` by `t`, per channel.
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// One animal's style this frame: distinct palettes for founders, cropping flash,
/// starvation desaturation, or interim fallback. A wounded body that is not starving takes
/// the starving tint at half strength. `flash` is how far the accent leans toward
/// [`ANIMAL_CROPPING_FLASH_SRGB`] this frame (the meal flash, eased), `0..=1`.
///
/// `cond` is the condition shown ([`condition`], eased): up to 0.5 the body and rim take
/// the starving tint at `cond` times its strength (wounded at 0.5), and from there to 1
/// the whole style blends into the starving palette.
pub fn animal_style(animal: &Animal, flash: f32, cond: f32) -> Style {
    let cond = cond.clamp(0.0, 1.0);
    let style = animal_style_unwounded(animal, flash, false);
    let k = cond.min(0.5) * 2.0 * WOUNDED_TINT;
    let wounded = Style {
        wood: wilted(style.wood, k),
        crown: wilted(style.crown, k),
        heart: style.heart,
    };
    if cond <= 0.5 || animal.founder.is_none() {
        return wounded;
    }
    let starved = animal_style_unwounded(animal, flash, true);
    let t = (cond - 0.5) * 2.0;
    Style {
        wood: mix3(wounded.wood, starved.wood, t),
        crown: mix3(wounded.crown, starved.crown, t),
        heart: mix3(wounded.heart, starved.heart, t),
    }
}

fn animal_style_unwounded(animal: &Animal, flash: f32, is_starving: bool) -> Style {
    let Some(founder) = animal.founder else {
        return interim_style(animal.species);
    };

    // The accent, leaning toward the flash colour by `flash`.
    let lean = |accent: u32| {
        let (a, f) = (srgb_linear(accent), srgb_linear(ANIMAL_CROPPING_FLASH_SRGB));
        let t = flash.clamp(0.0, 1.0);
        [0, 1, 2].map(|i| a[i] + (f[i] - a[i]) * t)
    };

    match founder {
        Founder::Blind => {
            let body = if is_starving {
                ANIMAL_STARVING_BODY_SRGB
            } else {
                LITTERSHREDDER_BODY_SRGB
            };
            let rim = if is_starving {
                0x0038_3C4A
            } else {
                LITTERSHREDDER_RIM_SRGB
            };
            let accent = if is_starving {
                0x004E_5868
            } else {
                LITTERSHREDDER_FEELER_SRGB
            };
            Style {
                wood: srgb_linear(body),
                crown: srgb_linear(rim),
                heart: lean(accent),
            }
        }
        Founder::Browser => {
            let body = if is_starving {
                ANIMAL_STARVING_BODY_SRGB
            } else {
                FRONDGRAZER_BODY_SRGB
            };
            let head = if is_starving {
                0x003A_3E52
            } else {
                FRONDGRAZER_HEAD_SRGB
            };
            let accent = if is_starving {
                0x0068_7280
            } else {
                FRONDGRAZER_EYE_SRGB
            };
            Style {
                wood: srgb_linear(body),
                crown: srgb_linear(head),
                heart: lean(accent),
            }
        }
        // The lanternjaw's, and the interim glyph colours of a lineage without its own.
        _ => {
            let body = if is_starving {
                ANIMAL_STARVING_BODY_SRGB
            } else {
                LANTERNJAW_BODY_SRGB
            };
            let back = if is_starving {
                0x0038_3C4A
            } else {
                LANTERNJAW_BACK_SRGB
            };
            Style {
                wood: srgb_linear(body),
                crown: srgb_linear(back),
                heart: lean(LANTERNJAW_JAW_SRGB),
            }
        }
    }
}

/// One model cell's colours in linear light (its style: shadow, body, glint) and its
/// emissive colour in sRGB if its material glows: the founder's coat at the cell's material
/// and height band, a sense patch's accent leaning toward the meal flash by `flash`, and
/// the body's condition `cond` ([`condition`], eased): the coat wilted by `cond` times the
/// starving tint (a wounded body, 0.5, half as much; a starving one, 1, the whole), and a
/// sense patch past 0.5 blending into the starved accent, which it is at 1.
pub(crate) fn model_colours(
    founder: Founder,
    material: u8,
    band: u8,
    accent: bool,
    cond: f32,
    flash: f32,
) -> (Style, Option<u32>) {
    let cond = cond.clamp(0.0, 1.0);
    let sw = colours::animal(founder, material, band, accent, flash);
    let k = if accent { cond.min(0.5) } else { cond } * STARVING_TINT;
    let paint = |rgb| wilted(srgb_linear(rgb), k);
    let (mut wood, mut crown, mut heart) = (paint(sw.shadow), paint(sw.body), paint(sw.glint));
    if accent && cond > 0.5 {
        let c = srgb_linear(colours::STARVED_ACCENT);
        let t = (cond - 0.5) * 2.0;
        (wood, crown, heart) = (mix3(wood, c, t), mix3(crown, c, t), mix3(heart, c, t));
    }
    (Style { wood, crown, heart }, colours::animal_emission(founder, material, accent))
}

/// A lineage's body colour in linear light, for a carcass: the three glyph lineages'
/// own, and any other lineage's coat body (its first slot's low end).
fn animal_colour(founder: Founder) -> [f32; 3] {
    srgb_linear(match founder.name() {
        "littershredder" => LITTERSHREDDER_BODY_SRGB,
        "frondgrazer" => FRONDGRAZER_BODY_SRGB,
        "lanternjaw" => LANTERNJAW_BODY_SRGB,
        _ => colours::founder_coat(founder).first().map_or(LANTERNJAW_BODY_SRGB, |c| c.1),
    })
}

/// **A carcass's colour** in linear light at decay fraction `decay` (REMAINS-DRAW): its
/// lineage's body colour at [`CARCASS_DARKEN`], faded by `look` ([`RemainsLook::colour`]).
/// At decay 0 exactly the darkened body colour.
pub fn carcass_colour(founder: Founder, look: &RemainsLook, decay: f64) -> [f32; 3] {
    let dark = animal_colour(founder).map(|c| c * CARCASS_DARKEN);
    look.colour(dark, decay)
}

/// The cells one animal occupies, with the part each holds.
///
/// Public so a test can state the geometry without a grid or a world in the way. `x` is
/// **unwrapped** — a body near the seam reaches past the end of the strip and [`Animals`]
/// is what wraps it — and `z` beyond the back wall is returned as it is and dropped on
/// placement, exactly as [`super::stand::parts_of`] does.
pub fn cells_of(
    animal: &Animal,
    config: &FaunaConfig,
    style: u16,
    voxel_m: f64,
) -> Vec<(Cell, AnimalPart)> {
    cells_of_local(animal, config, style, voxel_m)
        .into_iter()
        .map(|(cell, part, _)| (cell, part))
        .collect()
}

/// [`cells_of`] with each cell's place in the body's own frame ([`sleep::Local`]), for a
/// body that can take the sleep pose: the articulated bodies on the ground. A body on a
/// wall and the interim block carry `None`.
pub fn cells_of_local(
    animal: &Animal,
    config: &FaunaConfig,
    style: u16,
    voxel_m: f64,
) -> Vec<(Cell, AnimalPart, Option<sleep::Local>)> {
    let site = animal.site;
    let sx = i64::from(site.x);

    let Some(founder) = animal.founder else {
        let mut out = Vec::with_capacity(4);
        for dz in 0..=INTERIM_SPAN {
            for dx in 0..=INTERIM_SPAN {
                out.push((
                    Cell {
                        x: sx + dx,
                        y: site.y + 1,
                        z: (i64::from(site.z) + dz) as u32,
                    },
                    AnimalPart::Interim(style),
                    None,
                ));
            }
        }
        return out;
    };

    if !(voxel_m > 0.0) || !animal.pose.is_finite() {
        return Vec::new();
    }
    // **The presenter draws the model body** (decisions §1;
    // `design/handoffs/voxel-body-anchors-2026-09-22.md`): the 2x readability shell is
    // retired, and what is drawn is the animal's own dimensions in metres, rounded up
    // to whole cells. On package L's ladder at 0.125 m the adult browser is 6x3x3 and
    // the adult shredder 3x1x1; at 0.25 m they are 3x2x2 and 2x1x1. A juvenile is drawn
    // smaller, because it is smaller.
    let body = config.founder(founder).body_at(animal.body);
    let length = ((body.length_m / voxel_m).ceil() as i64).max(1);
    let width = ((body.width_m / voxel_m).ceil() as i64).max(1);
    let height = ((body.height_m / voxel_m).ceil() as u32).max(1);
    let (fx, fz) = animal.pose.forward();
    let (step_x, step_z) = if fx.abs() >= fz.abs() {
        (if fx >= 0.0 { 1 } else { -1 }, 0)
    } else {
        (0, if fz >= 0.0 { 1 } else { -1 })
    };
    let (side_x, side_z) = (-step_z, step_x);
    let anchor_x = (animal.pose.x / voxel_m).floor() as i64;
    let anchor_z = (animal.pose.z / voxel_m).floor() as i64;
    let facing_right = fx >= 0.0;
    let mut out = Vec::new();

    match founder {
        Founder::Blind if animal.mobility.climb.is_some() => {
            // On a wall (package mobility, interim): the crawler stood on end in the air
            // column beside the face, head up the face or down it.
            let climb = animal.mobility.climb.expect("a body on a wall");
            let feet = i64::from(animal.sense_layer(voxel_m)) + 1;
            for along in 0..length {
                let y = if climb.ascending {
                    feet + along
                } else {
                    feet - along
                };
                if y < 0 {
                    continue;
                }
                let cell = Cell {
                    x: anchor_x,
                    y: y as u32,
                    z: anchor_z.max(0) as u32,
                };
                let part = if along + 1 == length {
                    AnimalPart::Head {
                        style,
                        facing_right,
                    }
                } else {
                    AnimalPart::Body {
                        style,
                        head: false,
                        facing_right,
                    }
                };
                out.push((cell, part, None));
            }
        }
        Founder::Blind => {
            // Low, tapered, segmented crawler.  Its head is the first shell cell in the
            // real forward mouth direction, never a decorative cell beyond the probe.
            let mut local = Vec::new();
            for along in 0..length {
                for across in 0..width {
                    let lateral = across - width / 2;
                    let part = if along + 1 == length {
                        AnimalPart::Head {
                            style,
                            facing_right,
                        }
                    } else {
                        AnimalPart::Body {
                            style,
                            head: false,
                            facing_right,
                        }
                    };
                    local.push((
                        sleep::Local {
                            a: along as i32,
                            c: lateral as i32,
                            row: 0,
                            bump: along + 1 != length,
                        },
                        part,
                    ));
                }
            }
            place_local(&mut out, &local, |a, c, row| Cell {
                x: anchor_x + i64::from(a) * step_x + i64::from(c) * side_x,
                y: site.y + 1 + row as u32,
                z: (anchor_z + i64::from(a) * step_z + i64::from(c) * side_z) as u32,
            });
        }
        Founder::Browser => {
            // Broad browser: a raised two-layer torso with only end legs below it leaves
            // a real projected gap under the belly.  The head remains on the mouth's own
            // reachable crown layer rather than climbing above its model contact.
            let mut local = Vec::new();
            for along in 0..length {
                for across in 0..width {
                    let lateral = across - width / 2;
                    let a = (along - length / 2) as i32;
                    let c = lateral as i32;
                    let front = along + 1 == length;
                    local.push((
                        sleep::Local {
                            a,
                            c,
                            row: height as i32 - 1,
                            bump: !front,
                        },
                        if front {
                            AnimalPart::Head {
                                style,
                                facing_right,
                            }
                        } else {
                            AnimalPart::Body {
                                style,
                                head: along + 2 == length,
                                facing_right,
                            }
                        },
                    ));
                    // Legs under the two ends, so the belly between them is a real
                    // projected gap at every drawn length. They run from the ground to
                    // the torso: package L's 0.375 m browser is three cells tall at
                    // 0.125 m, and a one-cell leg left its torso floating.
                    if height > 1 && (along == 0 || along + 1 == length) {
                        for leg_y in 1..height {
                            local.push((
                                sleep::Local {
                                    a,
                                    c,
                                    row: leg_y as i32 - 1,
                                    bump: false,
                                },
                                AnimalPart::Body {
                                    style,
                                    head: false,
                                    facing_right,
                                },
                            ));
                        }
                    }
                }
            }
            place_local(&mut out, &local, |a, c, row| Cell {
                x: anchor_x + i64::from(a) * step_x + i64::from(c) * side_x,
                y: site.y + 1 + row as u32,
                z: (anchor_z + i64::from(a) * step_z + i64::from(c) * side_z) as u32,
            });
        }
        // The lanternjaw's, and the glyph of any lineage without its own.
        _ => {
            // Interim (stage 1, its body plan open): a box of its ladder size, the front
            // column the jaw. The strike is a pose offset: a crouch (one row lower) in the
            // windup, a stretch (one cell longer) in the lunge.
            let (length, height) = match animal.strike.map(|s| s.phase) {
                Some(StrikePhase::Windup) => (length, height.saturating_sub(1).max(1)),
                Some(StrikePhase::Lunge) => (length + 1, height),
                _ => (length, height),
            };
            let mut local = Vec::new();
            for along in 0..length {
                for across in 0..width {
                    let a = (along - length / 2) as i32;
                    let c = (across - width / 2) as i32;
                    let front = along + 1 == length;
                    for row in 0..height {
                        let top = row + 1 == height;
                        local.push((
                            sleep::Local {
                                a,
                                c,
                                row: row as i32,
                                bump: top && !front,
                            },
                            if front && top {
                                AnimalPart::Head {
                                    style,
                                    facing_right,
                                }
                            } else {
                                AnimalPart::Body {
                                    style,
                                    head: front,
                                    facing_right,
                                }
                            },
                        ));
                    }
                }
            }
            place_local(&mut out, &local, |a, c, row| Cell {
                x: anchor_x + i64::from(a) * step_x + i64::from(c) * side_x,
                y: site.y + 1 + row as u32,
                z: (anchor_z + i64::from(a) * step_z + i64::from(c) * side_z) as u32,
            });
        }
    }
    out
}

/// Put a glyph body's local cells in the world through `cell_at`.
fn place_local(
    out: &mut Vec<(Cell, AnimalPart, Option<sleep::Local>)>,
    local: &[(sleep::Local, AnimalPart)],
    cell_at: impl Fn(i32, i32, i32) -> Cell,
) {
    for &(l, part) in local {
        out.push((cell_at(l.a, l.c, l.row), part, Some(l)));
    }
}

/// One unsimulated animal placed for drawing ([`Animals::stamp_specimens`]): its name in
/// the model library's `specimens`, the anchor cell (just above its support face, as a
/// founder's), and its heading.
#[derive(Clone, Debug, PartialEq)]
pub struct Specimen {
    pub name: String,
    pub anchor: Cell,
    pub heading_rad: f64,
}

/// Every animal of a frame, as voxels plus the styles they paint with.
///
/// Indexed `(z · width + x) · height + y`, the roof map's and [`super::stand::Stands`]'s
/// layout, so the presenter's inner loop touches this grid the same way it touches those.
pub struct Animals {
    width: u32,
    height: u32,
    depth: u32,
    /// Per voxel, the part in it and its **pose byte**, stored only where something is
    /// stamped (R3-PACKER, [`SparseGrid`]): the byte is an animal cell's [`sleep::Class`]
    /// and pose entry, 0 for a body not posing, or, in an empty voxel under a settling
    /// torso, the byte of the faceless leg cell the sink stamps there ([`Animals::pose_at`]).
    grid: SparseGrid<(AnimalPart, u8)>,
    /// Every grid index this rebuild wrote, once each: what the next rebuild clears
    /// instead of the whole grid, and what a packer walks instead of every voxel.
    stamped: Vec<u32>,
    styles: Vec<Style>,
    /// This rebuild's style index for each `(model material, starving)`, or `u16::MAX`:
    /// the model path's styles are shared across animals.
    model_styles: Vec<u16>,
    /// Whether model styles carry emissive colours ([`Animals::set_emission`]): the GPU
    /// renderer's lit tier with emission on.
    emission: bool,
    /// Each style's emissive colour in linear light, beside `styles`; shorter than it, or
    /// `None`, for a style that does not emit ([`colours::animal_emission`]).
    emits: Vec<Option<[f32; 3]>>,
    /// This rebuild's pose entries, index 0 unused (a cell's entry 0 is no pose); and each
    /// entry's index by its bits, so animals in the same pose share one.
    entries: Vec<PoseEntry>,
    entry_of: FxHashMap<[u32; 12], u8>,
    /// Each animal's sleep weight (0 awake to 1 asleep) and whether it was asleep, by id, at
    /// the last rebuild: presentation memory, so a body that falls asleep or wakes takes
    /// [`sleep::BLEND_S`] over it. Every founder in the last rebuild has an entry, so an
    /// animal not in it is new.
    sleep_blend: FxHashMap<u64, (f32, bool)>,
    /// Each animal's idle memory by id at the last rebuild ([`Idle`]), kept the same way.
    idle_blend: FxHashMap<u64, Idle>,
    /// The idle actions' knobs (`[figures.idle]`): how often each founder's come, and which.
    idle_actions: idle::IdleConfig,
    /// Each animal's hunker weight (0 standing to 1 clamped down) and whether it was
    /// hunkered, by id, at the last rebuild ([`hunker`]), kept the same way; and the seconds
    /// a hunker takes ([`Animals::set_hunker_s`]).
    hunker_blend: FxHashMap<u64, (f32, bool)>,
    hunker_s: f64,
    /// Each eating (or just-eaten) animal's meal-flash weight by id, 0 to 1, at the last
    /// rebuild: it rises over [`MEAL_FLASH_FADE_S`] while the animal crops and falls back
    /// after, so the flash eases in and out. Kept the same way as the sleep blend.
    flash_blend: FxHashMap<u64, f32>,
    /// Each cropping (or just-cropped) animal's feeding-clip weight by id, 0 to 1 before its
    /// ease, and whether it was cropping, at the last rebuild (FEED-RIG, [`super::rig`]): it
    /// rises over [`super::rig::FEED_EASE_S`] while the animal crops (the reach) and falls
    /// after (the return), on the ground only. Kept the same way as the meal flash.
    feed_blend: FxHashMap<u64, (f32, bool)>,
    /// Each animal's aim memory by id at the last rebuild ([`Aim`], FEED-ROLLOUT round 2):
    /// where its last bite is from its feet and heading, eased, so a new bite never snaps
    /// the reach. Kept the same way as the feeding clip.
    aim_blend: FxHashMap<u64, Aim>,
    /// `VoxelConfig::meal_flash`: how far the accent leans toward the flash at its height.
    meal_flash: f32,
    /// GLOW-EASE round 3: each animal's shown condition ([`condition`]) by id at the last
    /// rebuild, moving toward its condition at one per [`Animals::set_condition_fade_s`]
    /// seconds of sim time. Every founder in the last rebuild has an entry, so a body first
    /// seen shows its condition as it is.
    cond_blend: FxHashMap<u64, f32>,
    cond_fade_s: f64,
    /// The tick of the last rebuild, which is what the blend's elapsed time is read from.
    last_tick: Option<u64>,
    /// Every body cell this rebuild wrote and the animal that wrote it, in writing order
    /// (a later write of the same cell wins): picking and the highlight read it
    /// ([`Animals::owner_at`], [`Animals::cells_of`]).
    owners: Vec<(u32, u64)>,
    /// The animal being stamped, or [`NO_OWNER`].
    owner: u64,
    /// REMAINS-DRAW: how a dead body's colour and size follow its decay
    /// ([`Animals::set_remains_look`]).
    remains_look: RemainsLook,
}

/// No animal: what carcasses, specimens and marks are stamped under.
const NO_OWNER: u64 = u64::MAX;


/// One animal's aim memory (FEED-ROLLOUT round 2, [`super::rig::AimTrack`]): the aim's
/// weight (before its ease) and whether it had a bite in reach, at the last rebuild; the
/// height above the feet (metres) and bearing from the heading (radians) it moves from, at
/// tick `start`, to the bite's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Aim {
    weight: f32,
    aimed: bool,
    from: [f32; 2],
    to: [f32; 2],
    start: u64,
}

impl Aim {
    /// The height and bearing at `tick`, eased from `from` to `to` since `start`.
    fn value_at(&self, tick: u64) -> [f32; 2] {
        let ease_ticks = super::rig::AIM_EASE_S / DT;
        let u = super::rig::ease((tick as f64 - self.start as f64) / ease_ticks) as f32;
        [0, 1].map(|i| self.from[i] + (self.to[i] - self.from[i]) * u)
    }
}

/// Metres beyond which a body's last bite is an old one, from somewhere it has walked away
/// from, and does not aim its reach.
const AIM_REACH_M: f64 = 4.0;

/// Where animal `a`'s last bite is (FEED-ROLLOUT round 2): the bitten cell's centre's
/// height above its feet (metres) and bearing from its heading (radians, the turn about up
/// that carries the heading onto it: the model's +x onto the bite), or `None` with no bite
/// in reach. A bite straight over the body has bearing 0.
fn bite_aim(a: &Animal, voxel_m: f64, width: u32) -> Option<[f32; 2]> {
    let s = a.bite.0?;
    if a.mobility.climb.is_some() || !(voxel_m > 0.0) {
        return None;
    }
    let ring = f64::from(width) * voxel_m;
    let feet_m = if a.pose.y_m.is_finite() && a.pose.y_m > 0.0 {
        a.pose.y_m
    } else {
        (f64::from(a.site.y) + 1.0) * voxel_m
    };
    let mut dx = (f64::from(s.x) + 0.5) * voxel_m - a.pose.x;
    if ring > 0.0 {
        dx -= ring * (dx / ring).round();
    }
    let dz = (f64::from(s.z) + 0.5) * voxel_m - a.pose.z;
    let dy = (f64::from(s.y) + 0.5) * voxel_m - feet_m;
    let across = dx.hypot(dz);
    if !(across <= AIM_REACH_M) {
        return None;
    }
    // the model's +x (forward) and +z (side) on the ground (`figure::Orient::axes`)
    let (sh, ch) = a.pose.heading_rad.sin_cos();
    let ahead = dx * sh + dz * ch;
    let side = -dx * ch + dz * sh;
    let bearing = if across < 0.5 * voxel_m { 0.0 } else { (-side).atan2(ahead) };
    Some([dy as f32, bearing as f32])
}

/// One animal's idle memory ([`idle`]): its idle weight (0 moving to 1 idling) and whether
/// it was idling, at the last rebuild; the ticks it has stood still; where it stood; and its
/// latest **full runs**, the ticks `[from, until)` over which its weight was full while it
/// idled (`until` `u64::MAX` while one lasts), latest first: an idle action plays only if it
/// started in one ([`Animals::idle_full_at`]). Four, so an action under way survives three
/// interruptions of its idling before it would be forgotten.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Idle {
    weight: f32,
    idle: bool,
    still: u64,
    at: [f64; 3],
    full: [(u64, u64); 4],
}

/// No full run.
const NO_RUN: (u64, u64) = (0, 0);

/// The full runs one rebuild on, at `tick`: one opens when the weight is full while idling,
/// and the open one closes when either stops.
fn advance_runs(mut full: [(u64, u64); 4], full_now: bool, tick: u64) -> [(u64, u64); 4] {
    let open = full[0].1 == u64::MAX;
    if full_now && !open {
        full.rotate_right(1);
        full[0] = (tick, u64::MAX);
    } else if !full_now && open {
        full[0].1 = tick;
    }
    full
}

/// One posing body's pose: each cell's pose byte (beside its cells), its torso row, the rows
/// its belly is marked (0 unless it sleeps), its entry, and its head's entry and move while
/// the head moves.
struct BodyPose {
    bytes: Vec<u8>,
    torso: i32,
    drop: i32,
    entry: u8,
    head: Option<(u8, HeadMove)>,
}

/// How far a starving animal's body falls toward grey and dark: the wilt tint at half
/// strength. Its accent turns D3/D4's `#7A2A78` instead.
pub const STARVING_TINT: f32 = 0.5;

impl Animals {
    /// An empty grid for a world of this shape.
    pub fn empty(width: u32, height: u32, depth: u32) -> Animals {
        Animals {
            width,
            height,
            depth,
            grid: SparseGrid::new(width as usize * height as usize * depth as usize, (AnimalPart::None, 0)),
            stamped: Vec::new(),
            styles: Vec::new(),
            model_styles: vec![u16::MAX; AnimalKey::COUNT],
            emission: false,
            emits: Vec::new(),
            entries: Vec::new(),
            entry_of: FxHashMap::default(),
            sleep_blend: FxHashMap::default(),
            idle_blend: FxHashMap::default(),
            idle_actions: idle::IdleConfig::default(),
            hunker_blend: FxHashMap::default(),
            hunker_s: hunker::DEFAULT_S,
            flash_blend: FxHashMap::default(),
            feed_blend: FxHashMap::default(),
            aim_blend: FxHashMap::default(),
            meal_flash: MEAL_FLASH_DEFAULT,
            cond_blend: FxHashMap::default(),
            cond_fade_s: 0.0,
            last_tick: None,
            owners: Vec::new(),
            owner: NO_OWNER,
            remains_look: RemainsLook::default(),
        }
    }

    /// REMAINS-DRAW: how dead bodies are drawn as they decay (`[render.remains]`), from the
    /// next stamp of the carcasses on.
    pub fn set_remains_look(&mut self, look: RemainsLook) {
        self.remains_look = look;
    }

    /// The seconds a hunker takes to go down or come up (`VoxelConfig::hunker_s`).
    pub fn set_hunker_s(&mut self, seconds: f64) {
        self.hunker_s = seconds.max(0.0);
    }

    /// How far an eating animal's accent leans toward the flash colour at the height of
    /// the flash (`VoxelConfig::meal_flash`), `0..=1`; 0 turns the flash off.
    pub fn set_meal_flash(&mut self, strength: f32) {
        self.meal_flash = if strength.is_finite() { strength.clamp(0.0, 1.0) } else { 0.0 };
    }

    /// Seconds a body's colours take to go from well to starving and back
    /// (`[light] colour_fade_s`, GLOW-EASE round 3); wounded is half way. 0: at once.
    pub fn set_condition_fade_s(&mut self, seconds: f32) {
        self.cond_fade_s = if seconds.is_finite() { f64::from(seconds.max(0.0)) } else { 0.0 };
    }

    /// One animal's shown condition this rebuild, `0..=1` ([`condition`], eased).
    pub(crate) fn condition_of(&self, animal: &Animal) -> f32 {
        self.cond_blend.get(&animal.id).copied().unwrap_or_else(|| condition(animal))
    }

    /// [`Animals::condition_of`] in [`COND_LEVELS`] steps, as voxel styles are keyed.
    pub(crate) fn condition_level(&self, animal: &Animal) -> u8 {
        (self.condition_of(animal) * f32::from(COND_LEVELS)).round() as u8
    }

    /// The condition a level shows.
    pub(crate) fn condition_amount(level: u8) -> f32 {
        f32::from(level.min(COND_LEVELS)) / f32::from(COND_LEVELS)
    }

    /// One animal's meal flash this rebuild in [`FLASH_LEVELS`] steps: its weight eased by
    /// a smoothstep, so it starts and stops gently. 0 when it is not flashing or the
    /// flash is off.
    pub(crate) fn flash_level(&self, animal: &Animal) -> u8 {
        if self.meal_flash <= 0.0 {
            return 0;
        }
        let w = self.flash_blend.get(&animal.id).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        let eased = w * w * (3.0 - 2.0 * w);
        (eased * f32::from(FLASH_LEVELS)).round() as u8
    }

    /// How far a flash level leans the accent toward the flash colour.
    pub(crate) fn flash_amount(&self, level: u8) -> f32 {
        self.meal_flash * f32::from(level) / f32::from(FLASH_LEVELS)
    }

    /// Every animal's sleep and idle weights at this rebuild, moved on from the last one by
    /// the time between them **at the state it had then**, so the weight at this tick is
    /// exactly where the last tick's pose entry extrapolated it to and a frame never jumps.
    /// A body seen for the first time is drawn as it is: one that is asleep when the world
    /// loads is not lowered by a blend nobody watched (and one standing still starts to
    /// idle after [`idle::HOLD_S`], as any other).
    fn advance_poses(&mut self, tick: u64, animals: &[Animal], voxel_m: f64) {
        let dt_ticks = self.last_tick.map_or(0, |t| tick.saturating_sub(t));
        let dt = dt_ticks as f64 * DT;
        self.last_tick = Some(tick);
        let mut seen: FxHashMap<u64, (f32, bool)> = FxHashMap::default();
        let mut idle: FxHashMap<u64, Idle> = FxHashMap::default();
        let mut hunkers: FxHashMap<u64, (f32, bool)> = FxHashMap::default();
        let mut flashes: FxHashMap<u64, f32> = FxHashMap::default();
        let mut conds: FxHashMap<u64, f32> = FxHashMap::default();
        let cond_step = if self.cond_fade_s > 0.0 { (dt / self.cond_fade_s) as f32 } else { 1.0 };
        let mut feeds: FxHashMap<u64, (f32, bool)> = FxHashMap::default();
        let mut aims: FxHashMap<u64, Aim> = FxHashMap::default();
        let aim_step = (dt / super::rig::AIM_EASE_S) as f32;
        let flash_step = if MEAL_FLASH_FADE_S > 0.0 {
            (dt / MEAL_FLASH_FADE_S) as f32
        } else {
            1.0
        };
        let hold = (idle::HOLD_S / DT).round() as u64;
        for a in animals {
            // COLONY C1: an undrawn colony has no pose state.
            if a.founder.is_none() || cubarium_voxel_fauna::anchored(a) {
                continue;
            }
            let asleep = a.state == State::Asleep;
            let blend = match self.sleep_blend.get(&a.id) {
                Some(&(b, was)) => sleep::advance_blend(b, was, dt),
                None if asleep => 1.0,
                None => 0.0,
            };
            seen.insert(a.id, (blend, asleep));
            // HUNKER: down while the body says so (not on a wall, which does not pose).
            let down = a.hunkered && a.mobility.climb.is_none();
            let hunkered = match self.hunker_blend.get(&a.id) {
                Some(&(b, was)) => hunker::advance_blend(b, was, dt, self.hunker_s),
                None if down => 1.0,
                None => 0.0,
            };
            hunkers.insert(a.id, (hunkered, down));
            // The meal flash: up while the body crops, down after; a body first seen
            // cropping starts from nothing and eases in like any other.
            let cropping = a.state == State::Cropping;
            let last = self.flash_blend.get(&a.id).copied().unwrap_or(0.0);
            let flash = if cropping { last + flash_step } else { last - flash_step };
            if flash > 0.0 || cropping {
                flashes.insert(a.id, flash.clamp(0.0, 1.0));
            }
            // The condition the colours show: toward the body's own, never faster than
            // the fade allows (round 3).
            let aim = condition(a);
            let shown = match self.cond_blend.get(&a.id) {
                Some(&c) if c < aim => (c + cond_step).min(aim),
                Some(&c) => (c - cond_step).max(aim),
                None => aim,
            };
            conds.insert(a.id, shown);
            // The feeding clip: in while the body crops on the ground, out after, moved on at
            // the state it had at the last rebuild (as the frame clock extrapolated it).
            let feeding = cropping && a.mobility.climb.is_none();
            let feed = match self.feed_blend.get(&a.id) {
                Some(&(w, was)) => super::rig::advance_weight(w, was, dt),
                None => 0.0,
            };
            if feed > 0.0 || feeding {
                feeds.insert(a.id, (feed, feeding));
            }
            // The aim (FEED-ROLLOUT round 2): toward the last bite while it is in reach,
            // its weight moved on at the state it had (as the frame clock extrapolated
            // it); a new place eases over from where the aim is at this tick.
            let target = bite_aim(a, voxel_m, self.width);
            let last = self.aim_blend.get(&a.id);
            let weight = last.map_or(0.0, |m| {
                (if m.aimed { m.weight + aim_step } else { m.weight - aim_step }).clamp(0.0, 1.0)
            });
            let aim = match (target, last) {
                (Some(t), Some(m)) if m.weight > 0.0 || m.aimed => {
                    let now = m.value_at(tick);
                    let mut t = t;
                    // the short way round to the new bearing
                    t[1] = now[1] + (t[1] - now[1] + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                        - std::f32::consts::PI;
                    let moved = (t[0] - m.to[0]).abs() > 0.02 || (t[1] - m.to[1]).abs() > 0.01;
                    if moved {
                        Some(Aim { weight, aimed: true, from: now, to: t, start: tick })
                    } else {
                        Some(Aim { weight, aimed: true, ..*m })
                    }
                }
                (Some(t), _) => Some(Aim { weight, aimed: true, from: t, to: t, start: tick }),
                (None, Some(m)) if weight > 0.0 => Some(Aim { weight, aimed: false, ..*m }),
                (None, _) => None,
            };
            if let Some(aim) = aim {
                aims.insert(a.id, aim);
            }
            // Idle: awake, standing (not walking, feeding or climbing), where it stood at
            // the last rebuild, fully woken, and so for the hold.
            let at = [a.pose.x, a.pose.z, a.pose.heading_rad];
            let last = self.idle_blend.get(&a.id);
            // A hunkered body is clamped still under its shield: it does not idle.
            let quiet = a.state == State::Resting
                && a.mobility.climb.is_none()
                && blend == 0.0
                && !down
                && hunkered == 0.0
                && last.is_some_and(|m| m.at == at);
            let still = if quiet { last.map_or(0, |m| m.still) + dt_ticks } else { 0 };
            let weight = last.map_or(0.0, |m| idle::advance_blend(m.weight, m.idle, dt));
            let idling = still >= hold;
            let full = last.map_or([NO_RUN; 4], |m| m.full);
            idle.insert(
                a.id,
                Idle {
                    weight,
                    idle: idling,
                    still,
                    at,
                    full: advance_runs(full, idling && weight >= 1.0, tick),
                },
            );
        }
        self.sleep_blend = seen;
        self.idle_blend = idle;
        self.hunker_blend = hunkers;
        self.flash_blend = flashes;
        self.cond_blend = conds;
        self.feed_blend = feeds;
        self.aim_blend = aims;
    }

    /// One animal's aim at this rebuild ([`super::rig::AimTrack`], FEED-ROLLOUT round 2):
    /// its weight and change per tick from here, and the height and bearing it is easing
    /// between; `None` for a body with no bite in reach and no aim easing out.
    pub(crate) fn aim(&self, animal: &Animal, tick: u64) -> Option<super::rig::AimTrack> {
        let m = self.aim_blend.get(&animal.id)?;
        let r = (DT / super::rig::AIM_EASE_S) as f32;
        let rate = if m.aimed && m.weight < 1.0 {
            r
        } else if !m.aimed && m.weight > 0.0 {
            -r
        } else {
            0.0
        };
        Some(super::rig::AimTrack { tick, weight: m.weight, rate, from: m.from, to: m.to, start: m.start })
    }

    /// One animal's feeding-clip weight at this rebuild (before its ease) and its change per
    /// tick from here, or `None` for a body not feeding and not easing out of it (FEED-RIG).
    pub(crate) fn feed_weight(&self, animal: &Animal) -> Option<(f32, f32)> {
        if animal.mobility.climb.is_some() {
            return None;
        }
        let &(w, feeding) = self.feed_blend.get(&animal.id)?;
        let r = (DT / super::rig::FEED_EASE_S) as f32;
        let rate = if feeding && w < 1.0 {
            r
        } else if !feeding && w > 0.0 {
            -r
        } else {
            0.0
        };
        (w > 0.0 || rate != 0.0).then_some((w, rate))
    }

    /// One animal's hunker weight at this rebuild and its change per tick from here, or
    /// `None` for a body standing and staying so (or on a wall, which does not pose).
    pub(crate) fn hunker_weight(&self, animal: &Animal) -> Option<(f32, f32)> {
        if animal.mobility.climb.is_some() {
            return None;
        }
        let &(w, down) = self.hunker_blend.get(&animal.id)?;
        let r = hunker::rate_per_tick(DT, self.hunker_s);
        let rate = if down && w < 1.0 {
            r
        } else if !down && w > 0.0 {
            -r
        } else {
            0.0
        };
        (w > 0.0 || rate != 0.0).then_some((w, rate))
    }

    /// One animal's idle weight at this rebuild and its change per tick from here, or
    /// `None` for a body that is not idling and not fading out of it.
    pub(crate) fn idle_weight(&self, animal: &Animal) -> Option<(f32, f32)> {
        if animal.mobility.climb.is_some() {
            return None;
        }
        let m = self.idle_blend.get(&animal.id)?;
        let r = idle::rate_per_tick(DT);
        let rate = if m.idle && m.weight < 1.0 {
            r
        } else if !m.idle && m.weight > 0.0 {
            -r
        } else {
            0.0
        };
        (m.weight > 0.0 || rate != 0.0).then_some((m.weight, rate))
    }

    /// Whether an idle action of `animal` starting at `tick` plays: its idle weight was full
    /// then, while it idled ([`Idle`]'s full runs). One under way when it leaves idling
    /// plays on, eased out with the idle weight.
    pub(crate) fn idle_full_at(&self, animal: &Animal, tick: i64) -> bool {
        let Ok(t) = u64::try_from(tick) else { return false };
        self.idle_blend
            .get(&animal.id)
            .is_some_and(|m| m.full.iter().any(|&(from, until)| from <= t && t < until))
    }

    /// The idle actions' knobs (`[figures.idle]`, [`Animals::set_idle_actions`]).
    pub(crate) fn idle_actions(&self) -> &idle::IdleConfig {
        &self.idle_actions
    }

    /// Set the idle actions' knobs (`[figures.idle]`) from the next rebuild on.
    pub fn set_idle_actions(&mut self, cfg: idle::IdleConfig) {
        self.idle_actions = cfg;
    }

    /// One animal's sleep weight at this rebuild and its change per tick from here, or
    /// `None` for a body that is awake and staying so (or on a wall, which does not pose).
    pub(crate) fn sleep_weight(&self, animal: &Animal) -> Option<(f32, f32)> {
        if animal.mobility.climb.is_some() {
            return None;
        }
        let &(w, asleep) = self.sleep_blend.get(&animal.id)?;
        let r = sleep::rate_per_tick(DT);
        let rate = if asleep && w < 1.0 {
            r
        } else if !asleep && w > 0.0 {
            -r
        } else {
            0.0
        };
        (w > 0.0 || rate != 0.0).then_some((w, rate))
    }

    /// The pose entry index for `e`: an existing one with the same bits, a new one, or, with
    /// the table full, the nearest (a body a hair off its own pose rather than no pose).
    fn intern(&mut self, e: PoseEntry) -> u8 {
        let key = [
            e.sleep,
            e.sleep_rate,
            e.drop,
            e.sleep_phase,
            e.idle,
            e.idle_rate,
            e.idle_phase,
            e.head.start,
            e.head.ticks,
            e.head.dip,
            e.hunker,
            e.hunker_rate,
        ]
        .map(f32::to_bits);
        if let Some(&i) = self.entry_of.get(&key) {
            return i;
        }
        if self.entries.is_empty() {
            self.entries.push(PoseEntry::ZERO);
        }
        if self.entries.len() < sleep::POSE_ENTRIES {
            let i = self.entries.len() as u8;
            self.entries.push(e);
            self.entry_of.insert(key, i);
            return i;
        }
        let cyc = |a: f32, b: f32| {
            let d = (a - b).abs();
            d.min(1.0 - d)
        };
        let far = |b: &PoseEntry| {
            (e.sleep - b.sleep).abs()
                + 20.0 * (e.sleep_rate - b.sleep_rate).abs()
                + 4.0 * (e.drop - b.drop).abs()
                + cyc(e.sleep_phase, b.sleep_phase)
                + (e.idle - b.idle).abs()
                + 20.0 * (e.idle_rate - b.idle_rate).abs()
                + cyc(e.idle_phase, b.idle_phase)
                + 4.0 * (e.head.dip - b.head.dip).abs()
                + 0.1 * (e.head.start - b.head.start).abs()
                + (e.hunker - b.hunker).abs()
                + 20.0 * (e.hunker_rate - b.hunker_rate).abs()
        };
        (1..self.entries.len())
            .min_by(|&i, &j| far(&self.entries[i]).total_cmp(&far(&self.entries[j])))
            .unwrap_or(1) as u8
    }

    /// This rebuild's pose entries ([`PoseEntry`]); index 0 is unused and holds zeros.
    /// Empty when no animal poses.
    pub fn pose_entries(&self) -> &[PoseEntry] {
        &self.entries
    }

    /// One posing body's pose ([`BodyPose`]) from its cells in its own frame and which of
    /// them are its head: its classes ([`sleep::classify`]), one entry for the body and,
    /// while its head moves ([`idle::move_near`], for a founder that moves its head,
    /// [`idle::moves_head`]), one for the head. A body only idling has its legs where they
    /// stand (its settle is 0), so the classes are the sleep's. A hunkering body
    /// (`hunkering`, its weight and rate) settles as a sleeper does, and with its baked
    /// hunker (`toward`) takes [`hunker::classify`]'s classes.
    #[allow(clippy::too_many_arguments)]
    fn pose_body(
        &mut self,
        animal: &Animal,
        tick: u64,
        local: &[sleep::Local],
        head: &[bool],
        asleep: Option<(f32, f32)>,
        idling: Option<(f32, f32)>,
        hunkering: Option<(f32, f32)>,
        toward: Option<&[ModelCell]>,
    ) -> BodyPose {
        let id = animal.id;
        let k = match (hunkering, toward) {
            (Some(_), Some(target)) => hunker::classify(local, target),
            _ => sleep::classify(local),
        };
        let (sw, sr) = asleep.unwrap_or((0.0, 0.0));
        let (iw, ir) = idling.unwrap_or((0.0, 0.0));
        let (hw, hr) = hunkering.unwrap_or((0.0, 0.0));
        let settles = asleep.is_some() || hunkering.is_some();
        let body = PoseEntry {
            sleep: sw,
            sleep_rate: sr,
            drop: if settles { k.drop as f32 } else { 0.0 },
            sleep_phase: if asleep.is_some() { sleep::phase(id) } else { 0.0 },
            idle: iw,
            idle_rate: ir,
            idle_phase: if idling.is_some() { idle::phase(id) } else { 0.0 },
            head: HeadMove::NONE,
            hunker: hw,
            hunker_rate: hr,
        };
        let entry = self.intern(body);
        let head_move = idling
            .and(animal.founder)
            .filter(|&f| idle::moves_head(f))
            .and_then(|f| idle::move_near(id, tick, DT, &self.idle_actions.of(f)))
            .filter(|m| self.idle_full_at(animal, m.start_tick))
            .map(|m| m.relative_to(tick));
        let head_entry = head_move.map(|m| (self.intern(PoseEntry { head: m, ..body }), m));
        let bytes = k
            .class
            .iter()
            .zip(head)
            .map(|(class, &is_head)| match (head_entry, is_head) {
                // A head folding away under a hunker keeps folding while it moves.
                (Some((e, _)), true) if *class == Some(sleep::Class::Leg1) => {
                    sleep::Class::Leg1.byte(e)
                }
                (Some((e, _)), true) => sleep::Class::Torso.byte(e),
                _ => class.map_or(0, |c| c.byte(entry)),
            })
            .collect();
        BodyPose {
            bytes,
            torso: k.torso,
            drop: if settles { k.drop } else { 0 },
            entry,
            head: head_entry,
        }
    }

    /// The empty voxels a posing body moves into: under a settling torso (the sleep's
    /// belly, [`Animals::mark`]), and under a dipping head. A head's are faceless
    /// torso-class cells (soft marks): the sink draws a plant or a vine over them, and the
    /// walk counts them as air for everything but finding the head.
    fn mark_pose(&mut self, view: &VoxelView<'_>, torso: &[Cell], head: &[Cell], p: &BodyPose) {
        self.mark(view, torso, p.drop, p.entry);
        let Some((e, m)) = p.head else {
            return;
        };
        let soft = sleep::Class::Torso.byte(e);
        if m.dip <= 0.0 {
            return;
        }
        for c in head {
            // Down by the dip and the settle, two rows at most (as far as the walk looks).
            for dy in 1..=(1 + p.drop).min(2) {
                self.put_mark(view, c.x, i64::from(c.y) - i64::from(dy), c.z, soft);
            }
        }
    }

    /// The pose byte at a voxel: an animal cell's class and entry, or, in an empty voxel
    /// under a settling torso, a faceless leg cell's. `x` wraps; outside the world is 0.
    #[inline]
    pub fn pose_at(&self, x: i64, y: i64, z: u32) -> u8 {
        if y < 0 || y >= i64::from(self.height) || z >= self.depth || self.grid.is_empty() {
            return 0;
        }
        self.grid.get(self.index(x, y as u32, z)).1
    }

    /// Give model styles their emissive colours ([`colours::animal_emission`]) from the
    /// next rebuild on. This is the animal half of the emission path; see
    /// `appearance::animal_emissive_glyph` for how an emitting cell is drawn.
    pub fn set_emission(&mut self, on: bool) {
        self.emission = on;
    }

    /// The emissive colour an animal part's cell glows in, in linear light, or `None`.
    #[inline]
    pub fn emission(&self, part: AnimalPart) -> Option<[f32; 3]> {
        let s = usize::from(part.style()?);
        self.emits.get(s).copied().flatten()
    }

    /// Rebuild from an animal view with the **dev-mode glyphs** ([`cells_of`]), or clear
    /// when a run has no animal layer. Reuses the allocation: the presenter calls this
    /// every frame.
    pub fn rebuild(&mut self, view: &VoxelView<'_>, fauna: Option<FaunaView<'_>>) {
        self.rebuild_inner(view, fauna, None, true);
    }

    /// The model pass's rebuild (H2): the pose and flash memory moved on to this tick for
    /// every animal, and nothing of a living animal stamped (carcasses and specimens are
    /// stamped after, as ever). The figures read the memory through
    /// [`crate::voxel::figure::specs`].
    pub fn rebuild_without_living(&mut self, view: &VoxelView<'_>, fauna: FaunaView<'_>) {
        self.rebuild_inner(view, Some(fauna), None, false);
    }

    /// Rebuild with the **baked models** ([`crate::voxel::model`]): a founder with a
    /// model stamps the size bin nearest its body's length, turned to the nearest quarter
    /// heading; one without draws [`cells_of`] exactly as [`Animals::rebuild`] does.
    pub fn rebuild_with(
        &mut self,
        view: &VoxelView<'_>,
        fauna: Option<FaunaView<'_>>,
        lib: &ModelLibrary,
    ) {
        let lib = lib.serves(view.config.voxel_m).then_some(lib);
        self.rebuild_inner(view, fauna, lib, true);
    }

    fn rebuild_inner(
        &mut self,
        view: &VoxelView<'_>,
        fauna: Option<FaunaView<'_>>,
        lib: Option<&ModelLibrary>,
        living: bool,
    ) {
        let c = view.config;
        if (self.width, self.height, self.depth) != (c.width, c.height, c.depth) {
            let (emission, hunker_s) = (self.emission, self.hunker_s);
            *self = Animals::empty(c.width, c.height, c.depth);
            self.emission = emission;
            self.hunker_s = hunker_s;
        } else {
            // Only what the last rebuild stamped: the grid is otherwise all empty.
            for i in self.stamped.drain(..) {
                self.grid.set(i as usize, (AnimalPart::None, 0));
            }
            self.styles.clear();
            self.emits.clear();
        }
        self.entries.clear();
        self.entry_of.clear();
        self.model_styles.fill(u16::MAX);
        self.owners.clear();
        self.owner = NO_OWNER;
        let Some(fauna) = fauna else {
            self.sleep_blend.clear();
            self.idle_blend.clear();
            self.hunker_blend.clear();
            return;
        };
        self.advance_poses(view.tick, fauna.animals, view.config.voxel_m);
        if !living {
            return;
        }
        // Animals arrive in id order, which is the order the styles are pushed in, so the
        // grid is a pure function of the view and not of any iteration accident. Two
        // animals on one face paint the same cells and the later id wins; which of two
        // identical interim blocks won is not a visible fact.
        for animal in fauna.animals {
            // COLONY C1: a colony is undrawn (colony plan §8): no interim glyph.
            if cubarium_voxel_fauna::anchored(animal) {
                continue;
            }
            self.owner = animal.id;
            // A parasite hatchling riding its host (interim, stage 1: plain voxels, no
            // final look): its own small box, lifted onto the host's back.
            if let Some(lift) = animal
                .attached
                .and_then(|hold| rider_lift(&fauna, hold.host, c.voxel_m))
            {
                let style = self.styles.len().min(u16::MAX as usize) as u16;
                if usize::from(style) != self.styles.len() {
                    break;
                }
                let flash = self.flash_amount(self.flash_level(animal));
                let cond = Self::condition_amount(self.condition_level(animal));
                self.styles.push(animal_style(animal, flash, cond));
                for (cell, part, _) in cells_of_local(animal, fauna.config, style, c.voxel_m) {
                    let on_back = Cell {
                        y: cell.y + lift,
                        ..cell
                    };
                    self.place(view, on_back, part);
                }
                continue;
            }
            let weight = self.sleep_weight(animal);
            let idling = self.idle_weight(animal);
            let hunkering = self.hunker_weight(animal);
            if let Some(cells) = lib.and_then(|lib| model_cells(lib, fauna.config, animal)) {
                let toward = hunkering
                    .and(lib)
                    .and_then(|lib| hunker_cells(lib, fauna.config, animal));
                let poses = Poses {
                    asleep: weight,
                    idling,
                    hunkering,
                    toward,
                };
                if !self.stamp_model(view, animal, c.voxel_m, cells, poses) {
                    break;
                }
            } else {
                let style = self.styles.len().min(u16::MAX as usize) as u16;
                if usize::from(style) != self.styles.len() {
                    break; // more than 65 535 animals in one strip: refuse to alias styles.
                }
                let flash = self.flash_amount(self.flash_level(animal));
                let cond = Self::condition_amount(self.condition_level(animal));
                self.styles.push(animal_style(animal, flash, cond));
                let cells = cells_of_local(animal, fauna.config, style, c.voxel_m);
                if animal.founder == Some(Founder::Lanternjaw) {
                    self.stamp_lure(view, animal, fauna.config, c.voxel_m);
                }
                let posing = weight.is_some() || idling.is_some() || hunkering.is_some();
                let local: Option<Vec<sleep::Local>> =
                    posing.then(|| cells.iter().map(|(_, _, l)| *l).collect()).flatten();
                match local {
                    Some(local) => {
                        // The glyph's head is its head cells, at the facing end.
                        let head: Vec<bool> = cells
                            .iter()
                            .map(|(_, part, _)| matches!(part, AnimalPart::Head { .. }))
                            .collect();
                        let pose = self.pose_body(
                            animal, view.tick, &local, &head, weight, idling, hunkering, None,
                        );
                        let (mut torso, mut heads) = (Vec::new(), Vec::new());
                        for (((cell, part, l), byte), is_head) in
                            cells.into_iter().zip(&pose.bytes).zip(head)
                        {
                            if self.place_with(view, cell, part, *byte) {
                                if l.is_some_and(|l| l.row == pose.torso) {
                                    torso.push(cell);
                                }
                                if is_head {
                                    heads.push(cell);
                                }
                            }
                        }
                        self.mark_pose(view, &torso, &heads, &pose);
                    }
                    None => {
                        for (cell, part, _) in cells {
                            self.place(view, cell, part);
                        }
                    }
                }
            }
        }
        self.owner = NO_OWNER;
    }

    /// The animal whose body is drawn in voxel `(x, y, z)` (`x` wraps), if any: the last one
    /// written there.
    pub fn owner_at(&self, x: i64, y: u32, z: u32) -> Option<u64> {
        if y >= self.height || z >= self.depth {
            return None;
        }
        let i = self.index(x, y, z) as u32;
        self.owners.iter().rev().find(|(c, _)| *c == i).map(|&(_, id)| id)
    }

    /// Every voxel animal `id`'s body is drawn in, `(x, y, z)` with `x` wrapped; a cell a
    /// later body painted over is left out.
    pub fn cells_of(&self, id: u64) -> Vec<(u32, u32, u32)> {
        let (w, h) = (self.width as usize, self.height as usize);
        self.owners
            .iter()
            .filter(|&&(i, who)| who == id && self.owner_at_index(i) == Some(id))
            .map(|&(i, _)| {
                let i = i as usize;
                let (col, y) = (i / h, i % h);
                ((col % w) as u32, y as u32, (col / w) as u32)
            })
            .collect()
    }

    /// Every drawn body cell and its animal, latest write winning, as
    /// `((x, y, z), id)` with `x` wrapped.
    pub fn owned_cells(&self) -> Vec<((u32, u32, u32), u64)> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut seen = rustc_hash::FxHashSet::default();
        let mut out = Vec::new();
        for &(i, id) in self.owners.iter().rev() {
            if seen.insert(i) {
                let iu = i as usize;
                let (col, y) = (iu / h, iu % h);
                out.push((((col % w) as u32, y as u32, (col / w) as u32), id));
            }
        }
        out
    }

    fn owner_at_index(&self, i: u32) -> Option<u64> {
        self.owners.iter().rev().find(|(c, _)| *c == i).map(|&(_, id)| id)
    }

    /// The empty voxels a settling torso comes down into, `1..=drop` rows under each of its
    /// torso-row cells: faceless leg cells of entry `e`, which the sink stamps over whatever
    /// else is there (a sprout under the belly is hidden while the body sleeps on it).
    fn mark(&mut self, view: &VoxelView<'_>, torso: &[Cell], drop: i32, e: u8) {
        for &cell in torso {
            for dy in 1..=drop {
                if let Some(class) = sleep::Classified::under(dy) {
                    self.put_mark(view, cell.x, i64::from(cell.y) - i64::from(dy), cell.z, class.byte(e));
                }
            }
        }
    }

    fn put_mark(&mut self, view: &VoxelView<'_>, x: i64, y: i64, z: u32, byte: u8) {
        if y < 0 || y >= i64::from(self.height) || z >= self.depth {
            return;
        }
        if view.material_at(x, y as u32, z).is_solid() {
            return;
        }
        let i = self.index(x, y as u32, z);
        let (part, pose) = self.grid.get(i);
        if part != AnimalPart::None {
            return;
        }
        if pose == 0 {
            self.stamped.push(i as u32);
            self.grid.set(i, (part, byte));
        }
    }

    /// Stamp one animal's model cells, posed as `poses` says (asleep, idling or hunkering,
    /// or blending). False when the styles would alias.
    fn stamp_model(
        &mut self,
        view: &VoxelView<'_>,
        animal: &Animal,
        voxel_m: f64,
        cells: &[ModelCell],
        poses: Poses<'_>,
    ) -> bool {
        let Poses {
            asleep: weight,
            idling,
            hunkering,
            toward,
        } = poses;
        if !(voxel_m > 0.0) || !animal.pose.is_finite() {
            return true;
        }
        // Asleep, idling (or blending): each cell's pose byte in the model's own frame, by
        // offset, and which are its head. A body neither stamps with no pose.
        let mut class_of: FxHashMap<[i32; 3], u8> = FxHashMap::default();
        let mut head_of: FxHashMap<[i32; 3], ()> = FxHashMap::default();
        let mut pose = None;
        let mut torso: Vec<Cell> = Vec::new();
        let mut heads: Vec<Cell> = Vec::new();
        if (weight.is_some() || idling.is_some() || hunkering.is_some())
            && animal.mobility.climb.is_none()
        {
            let local: Vec<sleep::Local> = cells
                .iter()
                .map(|m| sleep::Local {
                    a: m.offset[0],
                    c: m.offset[2],
                    row: m.offset[1],
                    bump: m.tag != Tag::Accent,
                })
                .collect();
            let torso_row = sleep::classify(&local).torso;
            let head = idle::head_of_model(&local, torso_row);
            let p = self.pose_body(
                animal, view.tick, &local, &head, weight, idling, hunkering, toward,
            );
            for ((m, &byte), &is_head) in cells.iter().zip(&p.bytes).zip(&head) {
                if byte != 0 {
                    class_of.insert(m.offset, byte);
                }
                if is_head && p.head.is_some() {
                    head_of.insert(m.offset, ());
                }
            }
            pose = Some(p);
        }
        let torso_row = pose.as_ref().map_or(i32::MIN, |p| p.torso);
        // A body on a wall is drawn at the layer its feet have reached (package mobility).
        let anchor = Cell {
            x: (animal.pose.x / voxel_m).floor() as i64,
            y: animal.sense_layer(voxel_m) + 1,
            z: (animal.pose.z / voxel_m).floor().max(0.0) as u32,
        };
        let cond = self.condition_level(animal);
        let flash = self.flash_level(animal);
        let Some(founder) = animal.founder else {
            return true;
        };
        // The body's highest cell: the back is lit and the belly dark.
        let top = cells.iter().map(|m| m.offset[1]).max().unwrap_or(0);
        let mut ok = true;
        let mut stamp = |cell: Cell, m: ModelCell| {
            if !ok {
                return;
            }
            let key = AnimalKey {
                founder,
                material: m.material,
                band: colours::band(m.offset[1], top),
                accent: m.tag == Tag::Accent,
                cond,
                flash,
            };
            let Some(style) = self.model_style(key) else {
                ok = false;
                return;
            };
            let byte = class_of.get(&m.offset).copied().unwrap_or(0);
            if self.place_with(view, cell, AnimalPart::Model(style), byte) && byte != 0 {
                if m.offset[1] == torso_row {
                    torso.push(cell);
                }
                if head_of.contains_key(&m.offset) {
                    heads.push(cell);
                }
            }
        };
        match animal.mobility.climb {
            // Interim wall pose: pitched flat against the face, head up or down it.
            Some(climb) => {
                let toward = wall_toward(&climb);
                model::each_animal_cell_on_wall(
                    cells,
                    anchor,
                    toward,
                    climb.ascending,
                    view,
                    &mut stamp,
                )
            }
            None => {
                model::each_animal_cell(cells, anchor, animal.pose.heading_rad, view, &mut stamp)
            }
        }
        if ok && let Some(p) = pose {
            self.mark_pose(view, &torso, &heads, &p);
        }
        ok
    }

    /// The style of one model cell's colour key, shared across animals. The colours are
    /// [`colours::animal`]'s; a starving body takes the wilt tint and its sense patch
    /// the starved accent.
    fn model_style(&mut self, key: AnimalKey) -> Option<u16> {
        let index = key.index();
        let cached = self.model_styles[index];
        if cached != u16::MAX {
            return Some(cached);
        }
        let style = u16::try_from(self.styles.len())
            .ok()
            .filter(|&s| s != u16::MAX)?;
        let (style_colours, emit) = model_colours(
            key.founder,
            key.material,
            key.band,
            key.accent,
            Self::condition_amount(key.cond),
            self.flash_amount(key.flash),
        );
        self.styles.push(style_colours);
        if self.emission
            && let Some(rgb) = emit
        {
            let s = usize::from(style);
            self.emits.resize(s + 1, None);
            self.emits[s] = Some(srgb_linear(rgb));
        }
        self.model_styles[index] = style;
        Some(style)
    }

    /// Whether model styles carry emissive colours ([`Animals::set_emission`]).
    pub fn emission_on(&self) -> bool {
        self.emission
    }

    /// A style of its own for one flat colour, with its emission when the emissive tier is
    /// on and `emits`. `None` when the styles would alias.
    fn flat_style(&mut self, srgb: [f32; 3], emits: bool) -> Option<u16> {
        let style = u16::try_from(self.styles.len())
            .ok()
            .filter(|&s| s != u16::MAX)?;
        self.styles.push(Style {
            wood: srgb,
            crown: srgb,
            heart: srgb,
        });
        if emits && self.emission {
            let s = usize::from(style);
            self.emits.resize(s + 1, None);
            self.emits[s] = Some(srgb);
        }
        Some(style)
    }

    /// **The lit lure** (predation §2.2, interim): one emissive voxel at a lanternjaw's
    /// tail tip, a row over its back, while its lure is held and it is awake.
    fn stamp_lure(&mut self, view: &VoxelView<'_>, animal: &Animal, config: &FaunaConfig, voxel_m: f64) {
        if !(animal.founder_state.lure > 0.0) || animal.state == State::Asleep {
            return;
        }
        let Some(founder) = animal.founder else { return };
        if !(voxel_m > 0.0) || !animal.pose.is_finite() {
            return;
        }
        let body = config.founder(founder).body_at(animal.body);
        let (fx, fz) = animal.pose.forward();
        let back = 0.5 * body.length_m;
        let x = ((animal.pose.x - back * fx) / voxel_m).floor() as i64;
        let mut z = ((animal.pose.z - back * fz) / voxel_m).floor();
        // WRAP-RENDER: on a torus the tail tip's row wraps round the depth.
        let wrap = view.config.wrap();
        if wrap.wrap_z {
            z = z.rem_euclid(f64::from(wrap.depth.max(1)));
        } else if z < 0.0 {
            return;
        }
        let rows = ((body.height_m / voxel_m).ceil() as u32).max(1);
        let Some(style) = self.flat_style(srgb_linear(LANTERNJAW_LURE_SRGB), true) else {
            return;
        };
        let cell = Cell {
            x,
            y: animal.sense_layer(voxel_m) + 1 + rows,
            z: z as u32,
        };
        self.place(view, cell, AnimalPart::Model(style));
    }

    /// **Carcasses** (predation §2.5, interim): every dead body (REMAINS) drawn as its dead
    /// animal's box lying flat and darkened, greying and washing out with its decay
    /// (REMAINS-DRAW, [`Animals::set_remains_look`]; drawn in, too, with shrink on), or — below [`RemainsConfig::collapsed_fraction`]
    /// (30 % shipped) of the organic matter it died with — as one small pale glyph. Bodies
    /// stamp in site order (then id), where two overlap. Call after [`Animals::rebuild`] or
    /// [`Animals::rebuild_with`]; a living body already on a cell keeps it.
    ///
    /// [`RemainsConfig::collapsed_fraction`]: cubarium_voxel_fauna::RemainsConfig::collapsed_fraction
    pub fn stamp_carcasses(&mut self, view: &VoxelView<'_>, fauna: &FaunaView<'_>) {
        let mut bodies: Vec<&cubarium_voxel_fauna::Remains> = fauna.remains.iter().collect();
        bodies.sort_by_key(|r| (r.site, r.id));
        self.stamp_remains(view, fauna.config, bodies.into_iter());
    }

    fn stamp_remains<'a>(
        &mut self,
        view: &VoxelView<'_>,
        config: &FaunaConfig,
        bodies: impl Iterator<Item = &'a cubarium_voxel_fauna::Remains>,
    ) {
        let v = view.config.voxel_m;
        if !(v > 0.0) {
            return;
        }
        for r in bodies {
            let Some(founder) = r.lineage else { continue };
            // COLONY C1: a colony leaves no carcass (colony plan §2, §8); should one ever be
            // recorded, it is undrawn.
            if founder == Founder::Colony {
                continue;
            }
            let phys = config.founder(founder);
            let site = r.site;
            let y = site.y + 1;
            let (cx, cz) = (i64::from(site.x), i64::from(site.z));
            if r.collapsed(&config.remains) {
                let Some(style) = self.flat_style(srgb_linear(REMAINS_SRGB), false) else {
                    return;
                };
                self.place_if_empty(view, Cell { x: cx, y, z: site.z }, AnimalPart::Model(style));
                continue;
            }
            // The body it died with, from its record; REMAINS-DRAW: with shrink on, drawn in
            // as it decays (its footprint only: it stays on the ground it lies on).
            let decay = r.decay_fraction(&config.remains);
            let look = self.remains_look;
            let scale = look.scale(decay);
            let body = phys.body_at(r.body.clamp(phys.core.body_min, phys.core.body_max));
            let length = ((scale * body.length_m / v).ceil() as i64).max(1);
            let width = ((scale * body.width_m / v).ceil() as i64).max(1);
            let (fx, fz) = (r.pose.heading_rad.sin(), r.pose.heading_rad.cos());
            let (step_x, step_z) = if fx.abs() >= fz.abs() {
                (if fx >= 0.0 { 1 } else { -1 }, 0)
            } else {
                (0, if fz >= 0.0 { 1 } else { -1 })
            };
            let (side_x, side_z) = (-step_z, step_x);
            let Some(style) = self.flat_style(carcass_colour(founder, &look, decay), false) else {
                return;
            };
            for along in 0..length {
                for across in 0..width {
                    let a = along - length / 2;
                    let c = across - width / 2;
                    let mut z = cz + a * step_z + c * side_z;
                    // WRAP-RENDER: on a torus the body's rows wrap round the depth.
                    if let Some(d) = super::stand::torus_depth(view) {
                        z = z.rem_euclid(i64::from(d));
                    } else if z < 0 {
                        continue;
                    }
                    // Each cell lies on its own column's ground near the body's site, so
                    // the body follows a slope instead of a flat slab standing out over
                    // it (or sunk into it); a cell over a drop deeper than that is left out.
                    let x = cx + a * step_x + c * side_x;
                    let (lo, hi) = (site.y.saturating_sub(CARCASS_DRAPE), site.y + CARCASS_DRAPE);
                    let Some(ground) = (lo..=hi).rev().find(|&yy| view.is_support(x, yy, z as u32)) else {
                        continue;
                    };
                    let cell = Cell { x, y: ground + 1, z: z as u32 };
                    self.place_if_empty(view, cell, AnimalPart::Model(style));
                }
            }
        }
    }

    /// **Specimens** (model pass MP-A): unsimulated animals drawn from the library's
    /// `specimens` at fixed placements, for `voxel_specimens`'s strip. Each stamps its adult
    /// model like a founder's (turned to the nearest quarter heading), in
    /// [`colours::specimen`]'s coat. Call after [`Animals::rebuild_with`]; a name the
    /// library lacks draws nothing.
    pub fn stamp_specimens(&mut self, view: &VoxelView<'_>, lib: &ModelLibrary, specimens: &[Specimen]) {
        if !lib.serves(view.config.voxel_m) {
            return;
        }
        for s in specimens {
            let Some(cells) = lib.specimen(&s.name).and_then(|m| m.select(f64::INFINITY)) else {
                continue;
            };
            let top = cells.iter().map(|m| m.offset[1]).max().unwrap_or(0);
            let mut placed = Vec::with_capacity(cells.len());
            model::each_animal_cell(cells, s.anchor, s.heading_rad, view, |c, m| placed.push((c, m)));
            let mut style_of: FxHashMap<(u8, u8), u16> = FxHashMap::default();
            for (cell, m) in placed {
                let band = colours::band(m.offset[1], top);
                let style = match style_of.get(&(m.material, band)) {
                    Some(&style) => style,
                    None => {
                        let Some(sw) = colours::specimen(&s.name, m.material, band) else {
                            break;
                        };
                        let Some(style) = u16::try_from(self.styles.len()).ok().filter(|&v| v != u16::MAX)
                        else {
                            return;
                        };
                        self.styles.push(Style {
                            wood: srgb_linear(sw.shadow),
                            crown: srgb_linear(sw.body),
                            heart: srgb_linear(sw.glint),
                        });
                        style_of.insert((m.material, band), style);
                        style
                    }
                };
                self.place(view, cell, AnimalPart::Model(style));
            }
        }
    }

    /// [`Animals::place`] on a cell no body holds.
    fn place_if_empty(&mut self, view: &VoxelView<'_>, cell: Cell, part: AnimalPart) {
        if self.at(cell.x, i64::from(cell.y), cell.z) == AnimalPart::None {
            self.place(view, cell, part);
        }
    }

    /// Write one cell, unless it is outside the world or inside solid terrain: a body does
    /// not paint inside rock, the same rule a stand's cells obey.
    fn place(&mut self, view: &VoxelView<'_>, cell: Cell, part: AnimalPart) {
        self.place_with(view, cell, part, 0);
    }

    /// [`Animals::place`] with the cell's pose byte. True when the cell was written.
    fn place_with(&mut self, view: &VoxelView<'_>, cell: Cell, part: AnimalPart, pose: u8) -> bool {
        if cell.y >= self.height || cell.z >= self.depth {
            return false;
        }
        if view.material_at(cell.x, cell.y, cell.z).is_solid() {
            return false;
        }
        let i = self.index(cell.x, cell.y, cell.z);
        if self.grid.get(i) == (AnimalPart::None, 0) {
            self.stamped.push(i as u32);
        }
        self.grid.set(i, (part, pose));
        if self.owner != NO_OWNER {
            self.owners.push((i as u32, self.owner));
        }
        true
    }

    /// Every cell an animal paints, and every empty voxel under a settling torso
    /// ([`Animals::pose_at`]), as `(x, y, z)` with `x` wrapped, in no particular order.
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
    pub fn at(&self, x: i64, y: i64, z: u32) -> AnimalPart {
        if y < 0 || y >= i64::from(self.height) || z >= self.depth || self.grid.is_empty() {
            return AnimalPart::None;
        }
        self.grid.get(self.index(x, y as u32, z)).0
    }

    /// The colours a part paints with.
    #[inline]
    pub fn style(&self, part: AnimalPart) -> Option<Style> {
        part.style().map(|s| self.styles[usize::from(s)])
    }

    /// Whether anything at all is drawn. The presenter skips its per-voxel lookup entirely
    /// on a world with no animals, which is every frame of a run with no fauna.
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }
}

#[cfg(test)]
#[path = "hunker_tests.rs"]
mod hunker_tests;

/// R3-PACKER-TESTS: the sparse grid's part and pose through rebuilds.
#[cfg(test)]
#[path = "animal_r3_tests.rs"]
mod r3_tests;

/// REMAINS-DRAW: a dead body's fade and shrink through the carcass stamp.
#[cfg(test)]
#[path = "remains_look_tests.rs"]
mod remains_look_tests;

#[cfg(test)]
mod tests {
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
    use cubarium_voxel_fauna::{Command, Fauna, FaunaConfig, Founder, StartingStores};

    use super::*;

    /// R3-PACKER: the sparse grid reads as the dense one did. A body cell or a leg mark
    /// placed past the x seam reads at the wrapped column, with its pose byte; a mark never
    /// lands on a body cell; the world's corner cells hold their own; and the next rebuild
    /// empties every stamped cell.
    #[test]
    fn the_sparse_grid_reads_through_the_seam_and_clears_as_the_dense_grid_did() {
        let w = world();
        let view = w.view();
        let c = view.config;
        let (wd, h, d) = (c.width, c.height, c.depth);
        let mut g = Animals::empty(wd, h, d);
        let body = AnimalPart::Body { style: 1, head: false, facing_right: true };
        assert!(g.place_with(&view, Cell { x: -1, y: 4, z: 0 }, body, 9));
        g.put_mark(&view, i64::from(wd), 3, 0, 17);
        g.put_mark(&view, -1, 4, 0, 33);
        g.place(&view, Cell { x: i64::from(wd - 1), y: h - 1, z: d - 1 }, AnimalPart::Model(2));
        g.place(&view, Cell { x: 0, y: 3, z: d - 1 }, AnimalPart::Interim(3));
        assert_eq!(g.at(i64::from(wd - 1), 4, 0), body, "x = -1 is the last column");
        assert_eq!(g.pose_at(i64::from(wd - 1), 4, 0), 9);
        assert_eq!(g.pose_at(-1, 4, 0), 9, "a mark never lands on a body cell");
        assert_eq!(g.at(0, 3, 0), AnimalPart::None, "a mark is no part");
        assert_eq!(g.pose_at(0, 3, 0), 17, "x = width is column 0");
        assert_eq!(g.pose_at(i64::from(wd), 3, 0), 17);
        assert_eq!(g.at(-1, i64::from(h) - 1, d - 1), AnimalPart::Model(2));
        assert_eq!(g.at(0, 3, d - 1), AnimalPart::Interim(3));
        assert_eq!(g.at(1, 4, 0), AnimalPart::None, "the seam's neighbour is empty");
        assert_eq!(g.pose_at(1, 3, 0), 0);
        assert_eq!(g.at(0, i64::from(h), 0), AnimalPart::None, "above the world is empty");
        assert_eq!(g.pose_at(0, -1, 0), 0, "below the world is empty");
        assert_eq!(g.cells().count(), 4, "each cell listed once");
        g.place(&view, Cell { x: 1, y: 2, z: 0 }, AnimalPart::Model(5));
        assert_eq!(g.at(1, 2, 0), AnimalPart::None, "nothing stamps into rock");
        g.rebuild(&view, None);
        for (x, y, z) in [(-1, 4, 0), (0, 3, 0), (-1, i64::from(h) - 1, d - 1), (0, 3, d - 1)] {
            assert_eq!(g.at(x, y, z), AnimalPart::None);
            assert_eq!(g.pose_at(x, y, z), 0);
        }
        assert_eq!(g.cells().count(), 0);
    }

    fn world() -> World {
        let c = VoxelConfig {
            width: 8,
            height: 6,
            depth: 3,
            voxel_m: 1.0,
            ..VoxelConfig::default()
        };
        let mut w = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                for y in 1..=2 {
                    w.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        w
    }

    #[test]
    fn founder_shells_scale_with_voxel_metres_and_keep_the_browser_head_at_its_front() {
        let c = VoxelConfig {
            voxel_m: 0.125,
            ..VoxelConfig::default()
        };
        let mut w = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                w.apply(WorldCommand::SetMaterial {
                    x,
                    y: 0,
                    z,
                    material: Material::Soil,
                });
            }
        }
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        assert!(fauna.apply(
            &w,
            Command::IntroduceFounder {
                x: 6,
                z: 4,
                founder: Founder::Browser,
                stores: StartingStores::FULL,
                heading_rad: std::f64::consts::FRAC_PI_2,
            }
        ));
        assert!(fauna.apply(
            &w,
            Command::IntroduceFounder {
                x: 2,
                z: 4,
                founder: Founder::Blind,
                stores: StartingStores::FULL,
                heading_rad: std::f64::consts::FRAC_PI_2,
            }
        ));
        let av = fauna.view();
        let animals = av.animals;
        let browser = cells_of(&animals[0], av.config, 0, c.voxel_m);
        let blind = cells_of(&animals[1], av.config, 1, c.voxel_m);

        // The **model body** on package L's ladder: the adult browser is 0.75 × 0.375 ×
        // 0.375 m, so six cells long, three wide and three tall at 0.125 m, and the adult
        // shredder 0.375 × 0.125 × 0.125 m, so three cells long and one wide.
        assert_eq!(
            browser.len(),
            6 * 3 + 2 * 3 * 2,
            "6×3 raised torso plus two-cell legs under both ends"
        );
        assert_eq!(blind.len(), 3, "three low crawler segments at 0.125 m");
        assert!(
            browser
                .iter()
                .any(|(c, p)| { c.x == 8 && c.y == 3 && matches!(p, AnimalPart::Head { .. }) }),
            "the browser head is the front column, on the torso layer"
        );
        assert!(browser.iter().any(|(c, _)| c.y == 1));
        assert!(browser.iter().all(|(c, _)| c.y <= 3));
        for leg_y in 1..=2 {
            assert!(browser.iter().any(|(c, _)| c.x == 3 && c.y == leg_y));
            assert!(browser.iter().any(|(c, _)| c.x == 8 && c.y == leg_y));
        }
        assert!(
            !browser
                .iter()
                .any(|(c, _)| (4..=7).contains(&c.x) && c.y < 3),
            "the torso leaves a visible belly gap between its legs"
        );
    }

    /// WX4: an awake browser is stamped exactly as [`cells_of`] with no pose at all; asleep,
    /// the same cells carry their classes and one pose entry, and the belly is marked.
    #[test]
    fn an_awake_browser_carries_no_pose_and_an_asleep_one_carries_its_settle() {
        let c = VoxelConfig {
            voxel_m: 0.125,
            ..VoxelConfig::default()
        };
        let mut w = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                w.apply(WorldCommand::SetMaterial {
                    x,
                    y: 0,
                    z,
                    material: Material::Soil,
                });
            }
        }
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        assert!(fauna.apply(
            &w,
            Command::IntroduceFounder {
                x: 6,
                z: 4,
                founder: Founder::Browser,
                stores: StartingStores::FULL,
                heading_rad: std::f64::consts::FRAC_PI_2,
            }
        ));
        let fv = fauna.view();
        let mut a = fv.animals[0];
        let body = |g: &Animals| {
            let mut v: Vec<_> = g.cells().filter(|&(x, y, z)| g.at(x.into(), y.into(), z).is_block()).collect();
            v.sort();
            v
        };
        let mut expect: Vec<_> = cells_of(&a, fv.config, 0, c.voxel_m)
            .into_iter()
            .map(|(c, _)| (c.x as u32, c.y, c.z))
            .collect();
        expect.sort();
        let mut awake = Animals::empty(c.width, c.height, c.depth);
        awake.rebuild(&w.view(), Some(fv));
        assert_eq!(body(&awake), expect);
        assert!(awake.pose_entries().is_empty());
        assert!(awake.cells().all(|(x, y, z)| awake.pose_at(x.into(), y.into(), z) == 0));
        assert_eq!(awake.cells().count(), expect.len(), "no marks");

        a.state = State::Asleep;
        let asleep_view = FaunaView {
            animals: std::slice::from_ref(&a),
            ..fv
        };
        let mut asleep = Animals::empty(c.width, c.height, c.depth);
        asleep.rebuild(&w.view(), Some(asleep_view));
        assert_eq!(body(&asleep), expect, "the body is stamped where it stands");
        assert_eq!(asleep.pose_entries().len(), 2);
        assert_eq!(
            asleep.pose_entries()[1],
            PoseEntry {
                sleep: 1.0,
                drop: 2.0,
                sleep_phase: sleep::phase(a.id),
                ..PoseEntry::ZERO
            }
        );
        for &(x, y, z) in &expect {
            assert_ne!(asleep.pose_at(x.into(), y.into(), z), 0);
        }
        let belly = asleep.cells().filter(|&(x, y, z)| {
            !asleep.at(x.into(), y.into(), z).is_block() && asleep.pose_at(x.into(), y.into(), z) != 0
        });
        assert!(belly.count() > 0, "the air under the belly carries faceless leg cells");
    }

    /// The weight the GPU draws every frame (the staged weight plus its rate times the
    /// frame's fraction of a tick) is continuous at 60 frames a second through falling
    /// asleep and waking: no frame moves it more than a frame's share of the blend. A body
    /// first seen asleep is not blended, and a gone body is forgotten.
    #[test]
    fn the_sleep_weight_is_continuous_across_frames() {
        let c = VoxelConfig::default();
        let mut soil = World::empty(c.clone());
        for x in 0..i64::from(c.width) {
            soil.apply(WorldCommand::SetMaterial {
                x,
                y: 0,
                z: 0,
                material: Material::Soil,
            });
        }
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        assert!(fauna.apply(
            &soil,
            Command::IntroduceFounder {
                x: 3,
                z: 0,
                founder: Founder::Browser,
                stores: StartingStores::FULL,
                heading_rad: 0.0,
            }
        ));
        let mut a = fauna.view().animals[0];
        let mut grid = Animals::empty(0, 0, 0);
        let mut frames = Vec::new();
        for tick in 100..180u64 {
            a.state = if (110..140).contains(&tick) { State::Asleep } else { State::Resting };
            grid.advance_poses(tick, &[a], 0.125);
            let (w, rate) = grid.sleep_weight(&a).unwrap_or((0.0, 0.0));
            for k in 0..3 {
                frames.push((w + rate * k as f32 / 3.0).clamp(0.0, 1.0));
            }
        }
        let frame = (1.0 / 60.0 / sleep::BLEND_S) as f32;
        let biggest = frames.windows(2).map(|p| (p[1] - p[0]).abs()).fold(0.0, f32::max);
        assert!(biggest <= frame + 1e-5, "a frame moved the weight {biggest}");
        assert_eq!(frames.iter().copied().fold(0.0, f32::max), 1.0, "it fell fully asleep");
        assert_eq!(*frames.last().unwrap(), 0.0, "and woke");

        let mut fresh = Animals::empty(0, 0, 0);
        a.state = State::Asleep;
        fresh.advance_poses(500, &[a], 0.125);
        assert_eq!(fresh.sleep_weight(&a), Some((1.0, 0.0)));
        fresh.advance_poses(501, &[], 0.125);
        assert!(fresh.sleep_blend.is_empty());
    }

    /// A browser standing at the centre of cell (8, 0, 8) of 0.125 m voxels, heading
    /// `heading_rad`, its last bite the cell `bite`.
    fn biting(heading_rad: f64, bite: Option<cubarium_voxel_flora::Site>) -> Animal {
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        let mut w = World::empty(VoxelConfig { voxel_m: 0.125, ..VoxelConfig::default() });
        for x in 0..16 {
            for z in 0..16 {
                w.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Soil });
            }
        }
        assert!(fauna.apply(
            &w,
            Command::IntroduceFounder { x: 8, z: 8, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad }
        ));
        let mut a = fauna.view().animals[0];
        a.pose.x = 8.5 * 0.125;
        a.pose.z = 8.5 * 0.125;
        a.pose.heading_rad = heading_rad;
        a.bite = cubarium_voxel_fauna::LastBite(bite);
        a
    }

    #[test]
    fn a_bite_aims_by_its_height_over_the_feet_and_its_bearing_from_the_heading() {
        use cubarium_voxel_flora::Site;
        use std::f32::consts::FRAC_PI_2;
        let at = |heading: f64, x: u32, y: u32, z: u32| {
            let a = biting(heading, Some(Site { x, y, z }));
            let feet = a.site.y + 1;
            bite_aim(&a, 0.125, 0).map(|[h, b]| (h - (y as f32 + 0.5 - feet as f32) * 0.125, b))
        };
        let close = |v: Option<(f32, f32)>, b: f32| v.is_some_and(|(dh, got)| dh.abs() < 1e-5 && (got - b).abs() < 1e-5);
        // heading 0 faces +z; heading a quarter faces +x
        assert!(close(at(0.0, 8, 12, 14), 0.0), "straight ahead");
        assert!(close(at(f64::from(FRAC_PI_2), 14, 12, 8), 0.0), "ahead, turned with the heading");
        // the model's side (+z of the body, the turn about up the other way) and behind
        assert!(close(at(f64::from(FRAC_PI_2), 8, 3, 14), -FRAC_PI_2));
        assert!(close(at(f64::from(FRAC_PI_2), 2, 3, 8), std::f32::consts::PI));
        // straight over the body: ahead; no bite, or one walked away from: none
        assert!(close(at(0.0, 8, 20, 8), 0.0));
        assert_eq!(bite_aim(&biting(0.0, None), 0.125, 0), None);
        assert_eq!(bite_aim(&biting(0.0, Some(Site { x: 8, y: 2, z: 8 + 64 })), 0.125, 0), None);
    }

    #[test]
    fn the_aim_eases_in_and_moves_to_a_new_bite_from_where_it_is() {
        use cubarium_voxel_flora::Site;
        let hz = 1.0 / DT;
        let mut a = biting(0.0, Some(Site { x: 8, y: 4, z: 12 }));
        let mut grid = Animals::empty(0, 0, 0);
        grid.advance_poses(100, &[a], 0.125);
        let first = grid.aim(&a, 100).expect("a bite in reach aims");
        assert_eq!(first.at(100.0, hz).weight, 0.0, "from the unaimed reach");
        let ease_ticks = (super::super::rig::AIM_EASE_S * hz).ceil() as u64;
        for t in 101..=100 + ease_ticks {
            grid.advance_poses(t, &[a], 0.125);
        }
        let t0 = 100 + ease_ticks;
        let settled = grid.aim(&a, t0).unwrap().at(t0 as f64, hz);
        assert!((settled.weight - 1.0).abs() < 1e-6, "eased fully in");
        // a new bite, higher and to one side: the aim starts where it was and gets there
        a.bite = cubarium_voxel_fauna::LastBite(Some(Site { x: 4, y: 20, z: 12 }));
        grid.advance_poses(t0 + 1, &[a], 0.125);
        let track = grid.aim(&a, t0 + 1).unwrap();
        let start = track.at((t0 + 1) as f64, hz);
        assert!((start.height_m - settled.height_m).abs() < 1e-6 && (start.bearing_rad - settled.bearing_rad).abs() < 1e-6);
        let target = bite_aim(&a, 0.125, 0).unwrap();
        let end = track.at((t0 + 1 + ease_ticks) as f64, hz);
        assert!((end.height_m - f64::from(target[0])).abs() < 1e-5 && (end.bearing_rad - f64::from(target[1])).abs() < 1e-5);
        // no bite any more: the weight eases back out, the place held
        a.bite = cubarium_voxel_fauna::LastBite(None);
        grid.advance_poses(t0 + 2, &[a], 0.125);
        assert!(grid.aim(&a, t0 + 2).unwrap().rate < 0.0);
    }

    /// A browser on soil, and a world to stamp it in.
    fn standing_browser() -> (World, Fauna) {
        let c = VoxelConfig {
            voxel_m: 0.125,
            ..VoxelConfig::default()
        };
        let mut w = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                w.apply(WorldCommand::SetMaterial {
                    x,
                    y: 0,
                    z,
                    material: Material::Soil,
                });
            }
        }
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        assert!(fauna.apply(
            &w,
            Command::IntroduceFounder {
                x: 6,
                z: 4,
                founder: Founder::Browser,
                stores: StartingStores::FULL,
                heading_rad: 0.0,
            }
        ));
        (w, fauna)
    }

    /// Stamp `a` at `tick` in `grid`.
    fn stamp_at(grid: &mut Animals, w: &World, fauna: &Fauna, a: &Animal, tick: u64) {
        let fv = fauna.view();
        let mut view = w.view();
        view.tick = tick;
        grid.rebuild(
            &view,
            Some(FaunaView {
                animals: std::slice::from_ref(a),
                ..fv
            }),
        );
    }

    /// Idle (WX4): a body that walks, or crops, never idles, however long it goes on; one
    /// that stands still starts to after the hold, with the breath and its head's own entry
    /// when a head move is due, and its head cells carrying that entry.
    #[test]
    fn a_moving_browser_has_no_idle_pose_and_a_standing_one_idles() {
        let (w, fauna) = standing_browser();
        let mut a = fauna.view().animals[0];
        let c = w.config().clone();
        let mut grid = Animals::empty(c.width, c.height, c.depth);
        for tick in 100..160u64 {
            a.state = if tick % 5 == 0 { State::Cropping } else { State::Resting };
            if tick >= 130 {
                a.state = State::Walking;
                a.pose.x += 0.01;
            }
            stamp_at(&mut grid, &w, &fauna, &a, tick);
            assert!(grid.pose_entries().is_empty(), "tick {tick}: no pose while it moves");
            assert!(grid.idle_weight(&a).is_none());
        }
        a.state = State::Resting;
        let hold = (idle::HOLD_S / DT) as u64;
        let mut idled = None;
        for tick in 160..400u64 {
            stamp_at(&mut grid, &w, &fauna, &a, tick);
            if !grid.pose_entries().is_empty() && idled.is_none() {
                idled = Some(tick);
            }
            // A head move: the head cells carry the head's entry, the rest the body's.
            if let Some(e) = grid.pose_entries().iter().position(|e| e.head != HeadMove::NONE) {
                let heads: Vec<_> = grid
                    .cells()
                    .filter(|&(x, y, z)| matches!(grid.at(x.into(), y.into(), z), AnimalPart::Head { .. }))
                    .collect();
                assert!(!heads.is_empty());
                for (x, y, z) in heads {
                    assert_eq!(usize::from(grid.pose_at(x.into(), y.into(), z) & 63), e);
                }
            }
        }
        // It last moved at tick 159.
        assert_eq!(idled, Some(159 + hold), "it idles once it has stood still for the hold");
        let e = grid.pose_entries()[1];
        assert_eq!((e.idle, e.sleep, e.drop), (1.0, 0.0, 0.0), "idle, not asleep: no settle");
        assert_eq!(e.idle_phase, idle::phase(a.id));
    }

    /// A littershredder idles (it breathes) but never moves its head.
    #[test]
    fn an_idle_littershredder_breathes_and_moves_no_head() {
        let (w, _) = standing_browser();
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        assert!(fauna.apply(
            &w,
            Command::IntroduceFounder {
                x: 6,
                z: 4,
                founder: Founder::Blind,
                stores: StartingStores::FULL,
                heading_rad: 0.0,
            }
        ));
        let mut a = fauna.view().animals[0];
        a.state = State::Resting;
        let c = w.config().clone();
        let mut grid = Animals::empty(c.width, c.height, c.depth);
        // Longer than two head-move slots, so a browser would have moved its head.
        for tick in 100..(100 + (3.0 * idle::IdleConfig::default().frondgrazer.apart_s[1] / DT) as u64) {
            stamp_at(&mut grid, &w, &fauna, &a, tick);
            assert!(grid.pose_entries().iter().all(|e| e.head == HeadMove::NONE));
        }
        assert_eq!(grid.pose_entries()[1].idle, 1.0, "it idles");
    }

    /// The idle weight the GPU draws every frame is continuous at 60 frames a second as a
    /// body stops and walks off, and never more than a frame's share of the blend.
    #[test]
    fn the_idle_weight_is_continuous_across_frames() {
        let (w, fauna) = standing_browser();
        let mut a = fauna.view().animals[0];
        let mut grid = Animals::empty(0, 0, 0);
        let mut frames = Vec::new();
        let _ = &w;
        for tick in 100..200u64 {
            let walking = !(110..160).contains(&tick);
            a.state = if walking { State::Walking } else { State::Resting };
            if walking {
                a.pose.x += 0.01;
            }
            grid.advance_poses(tick, &[a], 0.125);
            let (wt, rate) = grid.idle_weight(&a).unwrap_or((0.0, 0.0));
            for k in 0..3 {
                frames.push((wt + rate * k as f32 / 3.0).clamp(0.0, 1.0));
            }
        }
        let frame = (1.0 / 60.0 / idle::BLEND_S) as f32;
        let biggest = frames.windows(2).map(|p| (p[1] - p[0]).abs()).fold(0.0, f32::max);
        assert!(biggest <= frame + 1e-5, "a frame moved the weight {biggest}");
        assert_eq!(frames.iter().copied().fold(0.0, f32::max), 1.0, "it idled fully");
        assert_eq!(*frames.last().unwrap(), 0.0, "and stopped when it walked off");
    }

    /// An asleep body takes the sleep pose, not the idle one: the resting body that falls
    /// asleep fades its idle out while it settles, and idles again only once awake.
    #[test]
    fn an_asleep_browser_sleeps_and_does_not_idle() {
        let (w, fauna) = standing_browser();
        let mut a = fauna.view().animals[0];
        let c = w.config().clone();
        let mut grid = Animals::empty(c.width, c.height, c.depth);
        a.state = State::Resting;
        for tick in 100..140u64 {
            stamp_at(&mut grid, &w, &fauna, &a, tick);
        }
        assert_eq!(grid.pose_entries()[1].idle, 1.0);
        a.state = State::Asleep;
        for tick in 140..200u64 {
            stamp_at(&mut grid, &w, &fauna, &a, tick);
        }
        let entries = grid.pose_entries();
        assert!(entries.len() >= 2);
        for e in &entries[1..] {
            assert_eq!((e.sleep, e.idle, e.head), (1.0, 0.0, HeadMove::NONE));
            assert_eq!(e.drop, 2.0);
        }
        assert_eq!(grid.idle_weight(&a), None);
    }

    /// The meal flash eases: while a browser crops, its accent leans toward the flash
    /// colour a little more each tick, never further than the configured strength and
    /// never by a jump; once it stops, it leans back to its own colour within the fade.
    /// A strength of 0 is no flash at all.
    #[test]
    fn the_meal_flash_eases_in_and_out_within_its_strength() {
        let (w, fauna) = standing_browser();
        let mut a = fauna.view().animals[0];
        let eye = srgb_linear(FRONDGRAZER_EYE_SRGB);
        let flash = srgb_linear(ANIMAL_CROPPING_FLASH_SRGB);
        // How far the accent leans, along the channel where the two differ most.
        let ch = (0..3)
            .max_by(|&i, &j| (flash[i] - eye[i]).abs().total_cmp(&(flash[j] - eye[j]).abs()))
            .unwrap();
        let lean = |s: &Style| (s.heart[ch] - eye[ch]) / (flash[ch] - eye[ch]);
        let fade_ticks = (MEAL_FLASH_FADE_S / DT).ceil() as u64;
        for strength in [0.0f32, 0.2, 0.7] {
            let mut grid = Animals::empty(w.config().width, w.config().height, w.config().depth);
            grid.set_meal_flash(strength);
            // The most one tick may move it: the smoothstep's steepest slope over one
            // tick's share of the fade, plus one quantisation step.
            let step = strength
                * (1.5 * (DT / MEAL_FLASH_FADE_S) as f32 + 1.0 / f32::from(FLASH_LEVELS))
                + 1e-4;
            let mut last = 0.0f32;
            let mut tick = 1;
            a.state = State::Cropping;
            for _ in 0..fade_ticks + 2 {
                stamp_at(&mut grid, &w, &fauna, &a, tick);
                let l = lean(&grid.styles[0]);
                assert!(l >= last - 1e-4, "{strength}: the flash fell while eating");
                assert!(l - last <= step, "{strength}: tick {tick} jumped {}", l - last);
                assert!(l <= strength + 1e-3, "{strength}: leaned {l}");
                last = l;
                tick += 1;
            }
            assert!((last - strength).abs() < 1e-3, "{strength}: peaked at {last}");
            a.state = State::Resting;
            for _ in 0..fade_ticks + 2 {
                stamp_at(&mut grid, &w, &fauna, &a, tick);
                let l = lean(&grid.styles[0]);
                assert!(l <= last + 1e-4, "{strength}: the flash rose after eating");
                assert!(last - l <= step, "{strength}: tick {tick} dropped {}", last - l);
                last = l;
                tick += 1;
            }
            assert!(last.abs() < 1e-4, "{strength}: still leaning {last} after the fade");
        }
    }

    /// A carcass lies on the ground under each of its cells: across a step down its cells
    /// beyond the edge drop to the lower ground instead of standing out flat over it
    /// (Wrysk's "teal water artifact", 2026-10-08: a loftstrider's body as a floating slab).
    #[test]
    fn a_carcass_follows_the_ground_under_each_cell() {
        use cubarium_voxel_flora::Site;
        let c = VoxelConfig { width: 32, height: 12, depth: 16, voxel_m: 0.125, ..VoxelConfig::default() };
        let mut w = World::empty(c.clone());
        // Ground tops at y 5 left of x 16, y 3 from x 16 on: a two-cell step down.
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                let top = if x < 16 { 5 } else { 3 };
                for y in 0..=top {
                    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
        let mut fauna = cubarium_voxel_fauna::Fauna::new(FaunaConfig::placeholder());
        let site = Site { x: 15, y: 5, z: 8 };
        // Lying along +x across the step, a grown body of its lineage (REMAINS: its record).
        let id = fauna.lay_remains(site, Founder::Browser, 50.0, std::f64::consts::FRAC_PI_2, c.voxel_m).expect("a body");
        let max = fauna.config().founder(Founder::Browser).core.body_max;
        assert!(fauna.view().remains.iter().any(|r| r.id == id && r.body >= 0.99 * max), "fixture: a grown body");
        let view = w.view();
        let mut grid = Animals::empty(0, 0, 0);
        grid.rebuild(&view, None);
        grid.stamp_carcasses(&view, &fauna.view());
        let mut cells = Vec::new();
        for x in 0..i64::from(c.width) {
            for y in 0..i64::from(c.height) {
                if grid.at(x, y, 8) != AnimalPart::None {
                    cells.push((x, y));
                }
            }
        }
        assert!(cells.iter().any(|&(x, _)| x < 16) && cells.iter().any(|&(x, _)| x >= 16), "{cells:?}");
        for &(x, y) in &cells {
            assert!(view.is_solid(x, y as u32 - 1, 8), "cell ({x}, {y}) lies on the ground: {cells:?}");
            assert!(!view.is_solid(x, y as u32, 8), "cell ({x}, {y}) is not in the ground: {cells:?}");
        }
    }

    /// No animal layer is an empty grid and no lookup: the presenter's existing behaviour
    /// for a run without fauna, unchanged.
    #[test]
    fn no_fauna_is_an_empty_grid() {
        let w = world();
        let mut grid = Animals::empty(0, 0, 0);
        grid.rebuild(&w.view(), None);
        assert!(grid.is_empty());
        assert_eq!(grid.at(3, 3, 1), AnimalPart::None);
    }

    /// The largest channel apart of two styles.
    fn apart(a: Style, b: Style) -> f32 {
        [(a.wood, b.wood), (a.crown, b.crown), (a.heart, b.heart)]
            .iter()
            .flat_map(|(x, y)| (0..3).map(move |k| (x[k] - y[k]).abs()))
            .fold(0.0, f32::max)
    }

    /// GLOW-EASE round 3: a body's colours are continuous in its condition and keep the
    /// looks they had at well, wounded and starving.
    #[test]
    fn condition_colours_are_continuous_and_keep_the_three_looks() {
        let founder = Founder::Browser;
        for accent in [false, true] {
            let at = |c: f32| model_colours(founder, 0, 1, accent, c, 0.0).0;
            let n = 400;
            let whole = apart(at(0.0), at(1.0)).max(1e-6);
            for k in 0..n {
                let (a, b) = (k as f32 / n as f32, (k + 1) as f32 / n as f32);
                assert!(apart(at(a), at(b)) <= 4.0 * whole / n as f32 + 1e-6, "a step at {a} (accent {accent})");
            }
            let sw = colours::animal(founder, 0, 1, accent, 0.0);
            let plain = |t: f32| Style {
                wood: wilted(srgb_linear(sw.shadow), t),
                crown: wilted(srgb_linear(sw.body), t),
                heart: wilted(srgb_linear(sw.glint), t),
            };
            assert!(apart(at(0.0), plain(0.0)) < 1e-6, "well: the coat");
            assert!(apart(at(0.5), plain(WOUNDED_TINT)) < 1e-6, "wounded: half the tint");
            let starved = if accent {
                let c = srgb_linear(colours::STARVED_ACCENT);
                Style { wood: c, crown: c, heart: c }
            } else {
                plain(STARVING_TINT)
            };
            assert!(apart(at(1.0), starved) < 1e-6, "starving: the whole tint, the starved accent");
        }
    }

    /// GLOW-EASE round 3: a body that starts starving (or heals) shows its new condition
    /// only through intermediate ones, never faster than the fade allows; a body first seen
    /// shows its condition as it is; with no fade it switches at once.
    #[test]
    fn a_change_of_condition_eases_on_the_fade() {
        let mut soil = World::empty(VoxelConfig { width: 8, height: 2, depth: 1, voxel_m: 0.125, ..VoxelConfig::default() });
        for x in 0..8 {
            soil.apply(WorldCommand::SetMaterial { x, y: 0, z: 0, material: Material::Soil });
        }
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        assert!(fauna.apply(
            &soil,
            Command::IntroduceFounder { x: 3, z: 0, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }
        ));
        let well = fauna.view().animals[0];
        let mut starving = well;
        (starving.reserve, starving.body) = (0.0, 0.01);
        assert_eq!((condition(&well), condition(&starving)), (0.0, 1.0), "fixture");
        let fade = 2.0;
        let mut grid = Animals::empty(0, 0, 0);
        grid.set_condition_fade_s(fade);
        let mut shown = Vec::new();
        for tick in 100..240u64 {
            let a = if (110..160).contains(&tick) { starving } else { well };
            grid.advance_poses(tick, &[a], 0.125);
            shown.push(grid.condition_of(&a));
        }
        let per_tick = (DT / f64::from(fade)) as f32;
        let biggest = shown.windows(2).map(|p| (p[1] - p[0]).abs()).fold(0.0, f32::max);
        assert!(biggest <= per_tick + 1e-5, "a tick moved the condition {biggest}");
        assert!(shown.iter().any(|&c| c > 0.2 && c < 0.8), "it passed through between");
        assert_eq!(shown.iter().copied().fold(0.0, f32::max), 1.0, "it got there");
        assert_eq!(*shown.last().unwrap(), 0.0, "and back");

        let mut fresh = Animals::empty(0, 0, 0);
        fresh.set_condition_fade_s(fade);
        fresh.advance_poses(500, &[starving], 0.125);
        assert_eq!(fresh.condition_of(&starving), 1.0, "first seen: as it is");
        let mut steps = Animals::empty(0, 0, 0);
        steps.advance_poses(1, &[well], 0.125);
        steps.advance_poses(2, &[starving], 0.125);
        assert_eq!(steps.condition_of(&starving), 1.0, "no fade: at once");
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Animals {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.grid.heap_bytes(r, &child(path, "grid"));
        r.vec(&child(path, "stamped"), &self.stamped);
        r.vec(&child(path, "styles"), &self.styles);
        r.vec(&child(path, "model_styles"), &self.model_styles);
        r.vec(&child(path, "emits"), &self.emits);
        r.vec(&child(path, "entries"), &self.entries);
        r.vec(&child(path, "owners"), &self.owners);
        crate::memory::map(
            r,
            &child(path, "entry_of.payload_lower_bound"),
            &self.entry_of,
        );
        crate::memory::map(
            r,
            &child(path, "sleep_blend.payload_lower_bound"),
            &self.sleep_blend,
        );
        crate::memory::map(
            r,
            &child(path, "idle_blend.payload_lower_bound"),
            &self.idle_blend,
        );
        crate::memory::map(
            r,
            &child(path, "hunker_blend.payload_lower_bound"),
            &self.hunker_blend,
        );
        crate::memory::map(
            r,
            &child(path, "flash_blend.payload_lower_bound"),
            &self.flash_blend,
        );
        crate::memory::map(
            r,
            &child(path, "feed_blend.payload_lower_bound"),
            &self.feed_blend,
        );
        crate::memory::map(
            r,
            &child(path, "aim_blend.payload_lower_bound"),
            &self.aim_blend,
        );
        crate::memory::map(
            r,
            &child(path, "cond_blend.payload_lower_bound"),
            &self.cond_blend,
        );
    }
}
