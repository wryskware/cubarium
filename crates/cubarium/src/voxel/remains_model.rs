//! **REMAINS-MODEL: a dead body is drawn as its lineage's own model, lying on its side**
//! (`design/direction.md`, "Dead bodies are drawn as the animal's own model", 2026-12-03:
//! "draw the dead animal as its own model lying on its side, apply this fade to it, and drop
//! the white cube so the fade runs to the end" — "yah do your suggestion").
//!
//! The model is the one a living body of the lineage wears on the ground
//! ([`ModelLibrary::animal_in_mode`] in [`MobilityMode::Ground`]), in the size bin of the body's
//! length when it died, at its rest pose (no rig clip, no breath, no settle). It is rolled a
//! quarter turn about its own forward axis onto its side (its back to the world's side, its
//! `+z` side down), keeps the heading the record holds, and lies with its lowest point on the
//! top of the face the record says it lies on (`site.y + 1`), its cross-section centred over
//! the record's place. On a slope it lies level on its own face, as a living body stands on
//! its own face: the ground beside it may cover part of it uphill or leave a gap downhill.
//!
//! Its colours are the living model's (a healthy body's: the record keeps no condition),
//! faded by [`RemainsLook`] with its decay; with shrink on it shrinks toward its ground.
//! Presentation only: no rule reads any of it.
//!
//! Two drawings share this geometry: the figure pass ([`super::figure::remains_specs`], the
//! default) turns the model by [`axes`] at [`anchor`]; the stamped drawing (no figures, the
//! CPU presenter) stamps [`lying_cells`] into the animal grid. A lineage with no baked model
//! (the colonist) is drawn alive as its glyph body, and dead as that body ([`glyph_box`]),
//! lying the same way.

use cubarium_voxel_fauna::{FaunaConfig, Founder, MobilityMode, Remains};

use super::animal::AnimalPart;
use super::colours;
use super::model::{ModelCell, ModelLibrary};
use super::remains_look::RemainsLook;

/// The model dead body `r` is drawn with and its lineage: its lineage's own model on the
/// ground, in the bin of the body's length when it died (as a living body of that size
/// selects it; a size outside the lineage's range taken at its nearer end). `None` for a body
/// with no lineage, a colony (it leaves no body), or a lineage the library has no model for
/// (drawn as its glyph body instead, [`glyph_box`]).
pub fn body_cells<'l>(lib: &'l ModelLibrary, config: &FaunaConfig, r: &Remains) -> Option<(Founder, &'l [ModelCell])> {
    let founder = r.lineage.filter(|&f| f != Founder::Colony)?;
    let phys = config.founder(founder);
    let length = phys.body_at(r.body.clamp(phys.core.body_min, phys.core.body_max)).length_m;
    let cells = lib.animal_in_mode(founder, MobilityMode::Ground)?.select(length)?;
    (!cells.is_empty()).then_some((founder, cells))
}

/// The world axes of a model lying on its side, heading `heading_rad` (radians from `+z`
/// toward `+x`, as a standing figure's), drawn at `scale` of its size: its forward along the
/// heading, its up (its back) along the standing side axis `(−cos h, 0, sin h)`, and its side
/// (`+z`) straight down. A quarter turn about its forward axis (a rotation, never a mirror),
/// times `scale`.
pub fn axes(heading_rad: f64, scale: f64) -> [[f64; 3]; 3] {
    let (s, c) = heading_rad.sin_cos();
    [[s * scale, 0.0, c * scale], [-c * scale, 0.0, s * scale], [0.0, -scale, 0.0]]
}

/// Where a lying model's anchor goes, voxels, turned by [`axes`]`(r.pose.heading_rad,
/// scale)`: its lowest point on the top of the face `r` lies on (`site.y + 1`), and its
/// cross-section (the span of its rows, now across) centred over the record's place
/// `(pose.x, pose.z)`. A cell at offset `o` fills `[o − ½, o + ½]` along and across and
/// `[o, o + 1]` up in the model's own frame (the figure pass's cube).
pub fn anchor(offsets: &[[i32; 3]], r: &Remains, voxel_m: f64, scale: f64) -> [f64; 3] {
    let deepest = offsets.iter().map(|o| o[2]).max().unwrap_or(0);
    let low = offsets.iter().map(|o| o[1]).min().unwrap_or(0);
    let high = offsets.iter().map(|o| o[1]).max().unwrap_or(0) + 1;
    let middle = 0.5 * f64::from(low + high);
    let ax = axes(r.pose.heading_rad, scale);
    let ground = f64::from(r.site.y) + 1.0;
    [
        r.pose.x / voxel_m - ax[1][0] * middle,
        ground + scale * (f64::from(deepest) + 0.5),
        r.pose.z / voxel_m - ax[1][2] * middle,
    ]
}

/// The lying model as cells of a standing model's frame (forward `a`, `row` up, side `c`),
/// for the stamped drawing ([`super::model::each_animal_cell`] turns them to the heading's
/// quarter): each cell rolled as [`axes`] rolls it, its lowest row 0 (on the ground), its
/// cross-section centred on the anchor's column, all at `scale` (rounded to whole cells), each
/// with the height band it paints with in the standing model.
pub fn lying_cells(cells: &[ModelCell], scale: f64) -> Vec<(ModelCell, u8)> {
    let top = cells.iter().map(|m| m.offset[1]).max().unwrap_or(0);
    let deepest = cells.iter().map(|c| c.offset[2]).max().unwrap_or(0);
    let low = cells.iter().map(|c| c.offset[1]).min().unwrap_or(0);
    let middle = (low + top).div_euclid(2);
    let s = if scale.is_finite() { scale.clamp(0.0, 1.0) } else { 1.0 };
    let at = |v: i32| (f64::from(v) * s).round() as i32;
    cells
        .iter()
        .map(|m| {
            let offset = [at(m.offset[0]), at(deepest - m.offset[2]), at(m.offset[1] - middle)];
            (ModelCell { offset, ..*m }, colours::band(m.offset[1], top))
        })
        .collect()
}

/// The decay a dead body is drawn at: its record's ([`Remains::decay_fraction`]). Being eaten
/// (its remaining fraction falling) changes nothing in the drawing.
pub fn decay(r: &Remains, config: &FaunaConfig) -> f64 {
    r.decay_fraction(&config.remains)
}

/// A dead body's colour from its living model's `linear` colour at `decay` (the fade), and its
/// glowing part's light `emit` (linear) dimmed by [`RemainsLook::glow`]; `None` once dark.
pub fn colours(look: &RemainsLook, decay: f64, linear: [f32; 3], emit: Option<[f32; 3]>) -> ([f32; 3], Option<[f32; 3]>) {
    let glow = look.glow(decay);
    let emit = emit.filter(|_| glow > 0.0).map(|e| e.map(|v| v * glow));
    (look.colour(linear, decay), emit)
}

/// **The glyph body** of a lineage without a baked model, as a living one of its size is drawn
/// (`animal::cells_of_local`'s box for such a lineage, standing still): its length, width and
/// height in whole cells, the front column its jaw and its front top cell its head (facing
/// right when its heading points toward `+x`), in its own frame (`[a, row, c]`, forward,
/// up, side). Each part's style is 0.
pub fn glyph_box(config: &FaunaConfig, founder: Founder, body: f64, heading_rad: f64, voxel_m: f64) -> Vec<([i32; 3], AnimalPart)> {
    let phys = config.founder(founder);
    let b = phys.body_at(body.clamp(phys.core.body_min, phys.core.body_max));
    let cells = |m: f64| ((m / voxel_m).ceil() as i32).max(1);
    let (length, width, height) = (cells(b.length_m), cells(b.width_m), cells(b.height_m));
    let facing_right = heading_rad.sin() >= 0.0;
    let mut out = Vec::new();
    for along in 0..length {
        for across in 0..width {
            for row in 0..height {
                let front = along + 1 == length;
                let part = if front && row + 1 == height {
                    AnimalPart::Head { style: 0, facing_right }
                } else {
                    AnimalPart::Body { style: 0, head: front, facing_right }
                };
                out.push(([along - length / 2, row, across - width / 2], part));
            }
        }
    }
    out
}
