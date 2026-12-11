//! **DRONE-THIRD: the colony AI's drone in the world** (Wrysk, card 20261209-s5pmk: "we can add
//! like a 3rd person drone view too"; card 20261210-cmuup: "we should have a framebuffer that
//! renders onto the eyes, not color them into the model").
//!
//! The drone is a skinned fine model (`assets/fine-rigs/drone/`, from `art/drone/` built with
//! `--blank-screen`: its glass one colour, no eyes printed on it) drawn by the fine pass as one
//! posed instance where the first-person eye is, while the drone view is in third person.
//!
//! **Its face is a small image** the game draws ([`FACE_W`] x [`FACE_H`] pixels, RGBA8, row 0 at
//! the top, column 0 on the viewer's left as they face the drone). Each pixel is one palette
//! row of the drone's model, after its own colours ([`Face::first`]), and every voxel of the
//! glass names the row of the pixel it lies on ([`map_face`]): its model-frame middle projected
//! straight onto the screen's front plane (the model's z and y; the drone faces +x). The grid's
//! pixel is the finest level's voxel (7.8125 mm), laid on that level's lattice and centred on
//! the glass, so at the finest level each glass voxel is exactly one pixel; a coarser voxel
//! takes the pixel its middle lies on (the upper-left one of those it covers). Drawing a face
//! is rewriting those rows ([`face_rows`]): no shader reads the image, the palette does.
#![forbid(unsafe_code)]

use std::path::Path;

use anyhow::{Context, Result, ensure};
use cubarium_gpu::fine::{Colour, Model, word_voxel};
use cubarium_gpu::frig::Rig;
use cubarium_gpu::palette::srgb_linear;

/// The installed rig, relative to the checkout's root (`render.fine.drone_dir`'s default).
pub const DIR: &str = "assets/fine-rigs/drone";
/// Fine voxels a world voxel at the finest level, and the levels of its chain (the art
/// tool's: 7.8125 mm down to the world voxel).
pub const PER_WORLD: u32 = 16;
pub const LEVELS: usize = 5;
/// The face image's size, pixels: one a finest-level voxel of the glass (46 x 32 of them),
/// with a pixel's margin round it.
pub const FACE_W: u32 = 48;
pub const FACE_H: u32 = 34;
/// The glass's colour (`art/drone/model.py`'s `screen`): a pixel the face leaves clear.
pub const GLASS: u32 = 0x111724;
/// The clip the drone hovers in (its arms folded flat at its sides).
pub const HOVER_CLIP: &str = "rest";
/// A face word's colour bits (`fine::Grid::faces`).
const COLOUR_MASK: u32 = 0xfff;

/// Where the face's pixels are in a model's palette and on its glass ([`map_face`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    /// The palette row of pixel (0, 0); pixel (u, v) is `first + v * size[0] + u`.
    pub first: u32,
    pub size: [u32; 2],
    /// The colour a clear pixel shows (the glass, not emitting).
    pub glass: Colour,
    /// The grid on the screen's front plane, model frame (world voxels): its edge at the
    /// viewer's left (the lowest z), its top edge (the highest y), and a pixel's edge.
    pub left: f32,
    pub top: f32,
    pub pixel: f32,
}

impl Face {
    /// The pixel a model-frame point lies on (`None`: off the grid).
    pub fn pixel_of(&self, p: [f32; 3]) -> Option<(u32, u32)> {
        // A quarter pixel's bias: a coarser voxel's middle lies on a pixel edge, and takes the
        // pixel before it on both axes, whatever the rounding.
        let u = ((p[2] - self.left) / self.pixel - 0.25).floor();
        let v = ((self.top - p[1]) / self.pixel - 0.25).floor();
        (u >= 0.0 && v >= 0.0 && u < self.size[0] as f32 && v < self.size[1] as f32).then_some((u as u32, v as u32))
    }

    /// The palette row of pixel `(u, v)`.
    pub fn row(&self, (u, v): (u32, u32)) -> u32 {
        self.first + v * self.size[0] + u
    }
}

/// The drone's chain, its rig (for its clips) and its face.
#[derive(Clone, Debug)]
pub struct Drone {
    pub model: Model,
    pub rig: Rig,
    pub face: Face,
}

/// The palette entries of `model` that are colour `rgb` (sRGB hex): exactly, or as FRIG1's
/// six-bit colours store it.
fn entries_of(model: &Model, rgb: u32) -> Vec<usize> {
    let (exact, bin) = (srgb_linear(rgb), srgb_linear((rgb & 0xfcfcfc) | 0x020202));
    model.palette.iter().enumerate().filter(|(_, c)| c.base == exact || c.base == bin).map(|(k, _)| k).collect()
}

/// **Load the drone** from rig folder `dir` at `unit_m` metres a world voxel: its skinned
/// chain, its emitters lit from its `skin.json` (as the art tool's capture lights them), and its
/// glass mapped to a face of [`FACE_W`] x [`FACE_H`], clear.
pub fn load(dir: &Path, unit_m: f32) -> Result<Drone> {
    let rig = cubarium_gpu::frig::read(dir).with_context(|| format!("the drone's rig {}", dir.display()))?;
    let mut model = cubarium_gpu::fine_skin::model("drone (skinned)", &rig, unit_m, PER_WORLD, LEVELS)?;
    let skin: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("skin.json")).with_context(|| format!("{}/skin.json", dir.display()))?)?;
    ensure!(skin["blank_screen"] == true, "{}: not a blank-screen build (art/drone/rebuild.sh RUN --blank-screen)", dir.display());
    for s in skin["materials"].as_object().context("skin.json: no materials")?.values() {
        if s["emissive"] != true {
            continue;
        }
        let rgb = u32::from_str_radix(s["srgb"].as_str().context("skin.json: a material without srgb")?, 16)?;
        for k in entries_of(&model, rgb) {
            model.palette[k].emit = Some(srgb_linear(rgb));
        }
    }
    let screen = entries_of(&model, GLASS);
    ensure!(!screen.is_empty(), "{}: no glass colour #{GLASS:06x} in the model", dir.display());
    let face = map_face(&mut model, &screen, [FACE_W, FACE_H])?;
    Ok(Drone { model, rig, face })
}

/// **Map `model`'s glass to a face of `size` pixels**: every face of a voxel coloured one of
/// `screen` (palette entries) at any level names the palette row of the pixel its voxel's
/// middle lies on, and the model's palette grows by the face's rows, clear (the glass). The
/// grid is laid on the finest level's lattice, a pixel a voxel, centred on its glass voxels
/// (the spare pixel of an odd margin on the right and at the bottom).
pub fn map_face(model: &mut Model, screen: &[usize], size: [u32; 2]) -> Result<Face> {
    let finest = model.levels.first().context("a model with no levels")?;
    let is_screen = |w: u32| screen.contains(&((w & COLOUR_MASK) as usize));
    let (mut lo, mut hi) = ([u32::MAX; 2], [0u32; 2]);
    for f in finest.faces.iter().filter(|f| is_screen(f[1])) {
        let c = word_voxel(f[0]);
        for (k, a) in [2, 1].into_iter().enumerate() {
            lo[k] = lo[k].min(c[a]);
            hi[k] = hi[k].max(c[a]);
        }
    }
    ensure!(lo[0] <= hi[0], "{}: no glass voxels at the finest level", model.name);
    let n = [hi[0] - lo[0] + 1, hi[1] - lo[1] + 1];
    ensure!(n[0] <= size[0] && n[1] <= size[1], "{}: the glass is {} x {} voxels, more than the face's {} x {}", model.name, n[0], n[1], size[0], size[1]);
    let first = model.palette.len() as u32;
    let rows = size[0] * size[1];
    ensure!(first + rows <= COLOUR_MASK + 1, "{}: {} colours and a face of {rows} pixels pass a face word's {} colours", model.name, first, COLOUR_MASK + 1);
    let pixel = finest.size;
    let pad = [(size[0] - n[0]) / 2, (size[1] - n[1]) / 2];
    let left = finest.origin[2] + (lo[0] as f32 - pad[0] as f32) * pixel;
    let top = finest.origin[1] + ((hi[1] + 1) as f32 + pad[1] as f32) * pixel;
    let glass = model.palette[screen[0]];
    let face = Face { first, size, glass, left, top, pixel };
    for level in &mut model.levels {
        let (origin, s) = (level.origin, level.size);
        for f in level.faces.iter_mut().filter(|f| is_screen(f[1])) {
            let c = word_voxel(f[0]);
            let mid: [f32; 3] = std::array::from_fn(|a| origin[a] + (c[a] as f32 + 0.5) * s);
            // A coarse voxel past the finest glass's margin keeps the nearest pixel.
            let u = (((mid[2] - left) / pixel - 0.25).floor().max(0.0) as u32).min(size[0] - 1);
            let v = (((top - mid[1]) / pixel - 0.25).floor().max(0.0) as u32).min(size[1] - 1);
            f[1] = (f[1] & !COLOUR_MASK) | face.row((u, v));
        }
    }
    model.palette.extend(std::iter::repeat_n(glass, rows as usize));
    Ok(face)
}

/// **A face image's rows** (`rgba`: `size[0] * size[1]` pixels, RGBA8, row 0 at the top): a pixel
/// at least half opaque glows its colour (emitting, as the old printed eyes did); a clearer one
/// is the glass. `None` when `rgba` is not that many pixels.
pub fn face_rows(face: &Face, rgba: &[u8]) -> Option<Vec<Colour>> {
    let n = (face.size[0] * face.size[1]) as usize;
    (rgba.len() == n * 4).then(|| {
        rgba.chunks_exact(4)
            .map(|p| {
                if p[3] >= 128 {
                    let c = srgb_linear(u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]));
                    Colour { base: c, emit: Some(c) }
                } else {
                    face.glass
                }
            })
            .collect()
    })
}

#[cfg(test)]
#[path = "drone_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "drone_indep_tests.rs"]
mod indep_tests;
