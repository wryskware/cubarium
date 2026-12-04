//! **The grass candidates G-A..G-E** (plan `/build/scratch/GRASS-PLAN/plan.md` §3.3), built as
//! the plan words them. Prototype rules for the specimen only; none is chosen, none is a
//! default. Where the plan leaves a number open, it is a named constant here (a look knob)
//! and the LOOK-GRASS report says so.
//!
//! Near cells are eighths on the face's 8x8 grid (`x`, `z` in `0..8`), `y` up from the face.
//! Colours are today's species colours and their steps ([`super::step`]), never new hues.

use super::{Cell, CoverLook, Draws, Env, FaceIn, Level, NEAR, Neighbours, blend, step};
use cubarium_voxel_flora::Species;

const TURF: &[Species] = &[Species::Springturf];

/// The three value steps of a mid cell (G-A, G-C), darkest first.
pub const STEPS3: [f32; 3] = [-0.18, 0.0, 0.15];
/// G-B's four value steps.
pub const STEPS4: [f32; 4] = [-0.22, -0.08, 0.06, 0.18];
/// "Paler straw": straw lightened by this.
pub const PALE: f32 = 0.35;

/// The body colour of a face: its crown, or its straw when cured.
fn body(f: &FaceIn) -> u32 {
    if f.cured { f.colours.straw } else { f.colours.crown }
}

/// The tip colour: heart ice, or paler straw when cured.
fn tip(f: &FaceIn) -> u32 {
    if f.cured { step(f.colours.straw, PALE) } else { f.colours.heart }
}

/// **One mid cell per face** where `share` passes the face's draw, coloured by `colour`.
fn mid_cell(f: &FaceIn, share: f32, salt: u64, out: &mut Vec<Cell>, colour: impl FnOnce(&mut Draws) -> u32) {
    let mut d = Draws::new(f.site, salt);
    if d.unit() < share.clamp(0.0, 1.0) {
        let rgb = colour(&mut d);
        out.push(Cell { at: [0, 0, 0], rgb });
    }
}

// ---------------------------------------------------------------------------------------
// G-A blade tufts

/// G-A's most blades on a face (at cover x fill 1).
pub const GA_BLADES: f32 = 12.0;
/// A blade's height from the base size: `GA_MIN + (GA_MAX - GA_MIN) x size` eighths.
pub const GA_MIN: f32 = 4.0;
pub const GA_MAX: f32 = 14.0;
/// Each blade's height varies by up to this share either way.
pub const GA_VARY: f32 = 0.3;
/// Eighths of indigo wood at a blade's base.
pub const GA_BASE: i32 = 2;
/// The eight directions a blade's top leans one eighth in.
const DIRS: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

/// One blade: its base spot, height in eighths and lean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blade {
    pub at: (i32, i32),
    pub height: i32,
    pub lean: (i32, i32),
}

/// **G-A's blades on a face**: `round(12 x cover x fill)` at distinct hashed spots of the
/// 8x8 grid, each `4..14` eighths from the base size, +-30 % by its own draw, halved when
/// the face is stripped (grazed), its top leaning one eighth in a hashed direction.
pub fn ga_blades(f: &FaceIn) -> Vec<Blade> {
    let k = (f.cover * f.fill).clamp(0.0, 1.0);
    let n = (GA_BLADES * k).round() as usize;
    let mut d = Draws::new(f.site, 0xA1);
    let mut spots: [u8; 64] = std::array::from_fn(|i| i as u8);
    let base = GA_MIN + (GA_MAX - GA_MIN) * f.size.clamp(0.0, 1.0);
    let mut out = Vec::with_capacity(n);
    for i in 0..n.min(64) {
        let j = i + d.below((64 - i) as u64) as usize;
        spots.swap(i, j);
        let s = spots[i] as i32;
        let vary = 1.0 + GA_VARY * (2.0 * d.unit() - 1.0);
        let mut height = (base * vary).round().max(1.0) as i32;
        if f.stripped {
            height = (height / 2).max(1);
        }
        let lean = DIRS[d.below(8) as usize];
        out.push(Blade { at: (s % NEAR, s / NEAR), height, lean });
    }
    out
}

/// A blade's cells: base wood, body, tip; the top third displaced by its lean, then by
/// `bend` eighths along +x scaled by height squared (G-D's wind; 0 for G-A).
fn blade_cells(f: &FaceIn, b: &Blade, bend: f32, out: &mut Vec<Cell>) {
    let lean_from = b.height - (b.height + 2) / 3;
    for y in 0..b.height {
        let rgb = if y == b.height - 1 && b.height > GA_BASE {
            tip(f)
        } else if y < GA_BASE {
            f.colours.wood
        } else {
            body(f)
        };
        let (mut x, mut z) = b.at;
        if y >= lean_from {
            x += b.lean.0;
            z += b.lean.1;
        }
        let h = (y + 1) as f32 / b.height as f32;
        x += (bend * h * h).round() as i32;
        out.push(Cell { at: [x, y, z], rgb });
    }
}

/// G-A's mid cell: one per face where cover x fill passes its draw, in one of three steps
/// of the body colour. `sheen` (G-D) blends it toward the tip colour.
fn ga_mid(f: &FaceIn, sheen: f32, out: &mut Vec<Cell>) {
    mid_cell(f, f.cover * f.fill, 0xA2, out, |d| {
        let c = step(body(f), STEPS3[d.below(3) as usize]);
        if sheen > 0.0 { blend(c, tip(f), sheen) } else { c }
    });
}

pub struct BladeTufts;
pub static GA: BladeTufts = BladeTufts;

impl CoverLook for BladeTufts {
    fn name(&self) -> &'static str {
        "G-A"
    }
    fn title(&self) -> &'static str {
        "blade tufts"
    }
    fn species(&self) -> &'static [Species] {
        TURF
    }
    fn cells(&self, f: &FaceIn, _: &Neighbours, level: Level, _: &Env<'_>, out: &mut Vec<Cell>) {
        match level {
            Level::Near => {
                for b in ga_blades(f) {
                    blade_cells(f, &b, 0.0, out);
                }
            }
            Level::Mid => ga_mid(f, 0.0, out),
        }
    }
}

// ---------------------------------------------------------------------------------------
// G-B mosaic cells

/// G-B: the share of faces with a heart fleck.
pub const GB_FLECK: f32 = 1.0 / 20.0;

pub struct Mosaic;
pub static GB: Mosaic = Mosaic;

impl CoverLook for Mosaic {
    fn name(&self) -> &'static str {
        "G-B"
    }
    fn title(&self) -> &'static str {
        "mosaic cells"
    }
    fn species(&self) -> &'static [Species] {
        TURF
    }
    fn has_near(&self) -> bool {
        false
    }
    /// One world cell per face, two high when its draw falls under half its size; four
    /// steps of the body colour; none where its draw passes cover x fill; a heart fleck on
    /// about one face in twenty (paler straw when cured).
    fn cells(&self, f: &FaceIn, _: &Neighbours, _: Level, _: &Env<'_>, out: &mut Vec<Cell>) {
        let mut d = Draws::new(f.site, 0xB1);
        if d.unit() >= (f.cover * f.fill).clamp(0.0, 1.0) {
            return;
        }
        let tall = d.unit() < 0.5 * f.size.clamp(0.0, 1.0);
        let c = step(body(f), STEPS4[d.below(4) as usize]);
        let fleck = d.unit() < GB_FLECK;
        let top = if fleck { tip(f) } else { c };
        if tall {
            out.push(Cell { at: [0, 0, 0], rgb: c });
            out.push(Cell { at: [0, 1, 0], rgb: top });
        } else {
            out.push(Cell { at: [0, 0, 0], rgb: top });
        }
    }
}

// ---------------------------------------------------------------------------------------
// G-C swaths and tussocks

/// G-C's patch noise: lattice cells of the two octaves, voxels (1-3 m patches at 0.125 m).
pub const GC_CELL: f32 = 16.0;
pub const GC_FINE: f32 = 8.0;
/// A short patch keeps this share of a tall one's grass (so short is short, not bare).
pub const GC_FLOOR: f32 = 0.35;
/// Most clumps a face holds, and a clump's height range in eighths.
pub const GC_CLUMPS: f32 = 5.0;
pub const GC_LOW: f32 = 2.0;
pub const GC_HIGH: f32 = 12.0;
/// The mid cell is two high where the patch noise passes this.
pub const GC_TALL: f32 = 0.5;

fn lattice(ix: i64, iz: i64, salt: u64) -> f32 {
    super::unit(super::mix((ix as u64).wrapping_mul(0x9E37_79B9) ^ (iz as u64).wrapping_mul(0x85EB_CA77) ^ salt))
}

fn value_noise(x: f32, z: f32, cell: f32, salt: u64) -> f32 {
    let (fx, fz) = (x / cell, z / cell);
    let (ix, iz) = (fx.floor() as i64, fz.floor() as i64);
    let (tx, tz) = (fx - fx.floor(), fz - fz.floor());
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sz) = (s(tx), s(tz));
    let a = lattice(ix, iz, salt) + (lattice(ix + 1, iz, salt) - lattice(ix, iz, salt)) * sx;
    let b = lattice(ix, iz + 1, salt) + (lattice(ix + 1, iz + 1, salt) - lattice(ix, iz + 1, salt)) * sx;
    a + (b - a) * sz
}

/// **G-C's patch value** at world column `(x, z)`, `0..=1`: smooth noise of 1-3 m patches,
/// contrast-stretched. (Not ecology: the plan's open question is whether it should follow
/// the sim only.)
pub fn gc_patch(x: f32, z: f32) -> f32 {
    let n = (2.0 * value_noise(x, z, GC_CELL, 0xC1) + value_noise(x, z, GC_FINE, 0xC2)) / 3.0;
    let t = ((n - 0.25) / 0.5).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// G-C's grass share on a face: the patch times cover x fill, a short patch keeping
/// [`GC_FLOOR`].
fn gc_share(f: &FaceIn) -> (f32, f32) {
    let n = gc_patch(f.site.x as f32 + 0.5, f.site.z as f32 + 0.5);
    (n, (GC_FLOOR + (1.0 - GC_FLOOR) * n) * (f.cover * f.fill).clamp(0.0, 1.0))
}

pub struct Swaths;
pub static GC: Swaths = Swaths;

impl CoverLook for Swaths {
    fn name(&self) -> &'static str {
        "G-C"
    }
    fn title(&self) -> &'static str {
        "swaths and tussocks"
    }
    fn species(&self) -> &'static [Species] {
        TURF
    }
    fn cells(&self, f: &FaceIn, _: &Neighbours, level: Level, _: &Env<'_>, out: &mut Vec<Cell>) {
        let (n, t) = gc_share(f);
        // The patch times cover x fill sets the shade: darker short, lighter tall.
        let shade = STEPS3[((t * 3.0) as usize).min(2)];
        let c = step(body(f), shade);
        match level {
            Level::Near => {
                // Clumps of 3-5 blades on 2x2-eighth bases (16 slots), splayed outward.
                let clumps = (GC_CLUMPS * t).round() as usize;
                let height = GC_LOW + (GC_HIGH - GC_LOW) * t;
                let mut d = Draws::new(f.site, 0xC3);
                let mut slots: [u8; 16] = std::array::from_fn(|i| i as u8);
                for i in 0..clumps.min(16) {
                    let j = i + d.below((16 - i) as u64) as usize;
                    slots.swap(i, j);
                    let (bx, bz) = ((slots[i] % 4) as i32 * 2, (slots[i] / 4) as i32 * 2);
                    let blades = 3 + d.below(3) as usize;
                    for _ in 0..blades {
                        let (ox, oz) = (d.below(2) as i32, d.below(2) as i32);
                        let h = (height * (0.7 + 0.3 * d.unit())).round().max(1.0) as i32;
                        // Outward: away from the clump's middle, one eighth over its upper
                        // half and another over its top sixth.
                        let (sx, sz) = (2 * ox - 1, 2 * oz - 1);
                        for y in 0..h {
                            let out_by = i32::from(2 * y >= h) + i32::from(6 * y >= 5 * h);
                            out.push(Cell { at: [bx + ox + sx * out_by, y, bz + oz + sz * out_by], rgb: c });
                        }
                    }
                }
            }
            // Mid: two high in tall patches, one elsewhere, where cover x fill passes.
            Level::Mid => {
                let mut d = Draws::new(f.site, 0xC4);
                if d.unit() < (f.cover * f.fill).clamp(0.0, 1.0) {
                    out.push(Cell { at: [0, 0, 0], rgb: c });
                    if n > GC_TALL {
                        out.push(Cell { at: [0, 1, 0], rgb: c });
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// G-D wind-combed

/// The travelling wave: wavelength and speed in voxels (3 m, 1.5 m/s at 0.125 m), the
/// largest bend of a blade's top in eighths at full breeze, and the mid sheen's most.
pub const GD_WAVELENGTH: f32 = 24.0;
pub const GD_SPEED: f32 = 12.0;
pub const GD_BEND: f32 = 3.0;
pub const GD_SHEEN: f32 = 0.45;

/// **G-D's wave** at world `(x, z)` and `seconds`, `0..=1`: crests travelling toward +x
/// (the breeze's way), slightly skewed in z so they are not ruled lines.
pub fn gd_wave(x: f32, z: f32, seconds: f32) -> f32 {
    let k = std::f32::consts::TAU / GD_WAVELENGTH;
    0.5 + 0.5 * (k * (x + 0.3 * z - GD_SPEED * seconds)).sin()
}

pub struct WindCombed;
pub static GD: WindCombed = WindCombed;

impl CoverLook for WindCombed {
    fn name(&self) -> &'static str {
        "G-D"
    }
    fn title(&self) -> &'static str {
        "wind-combed (G-A + wind)"
    }
    fn species(&self) -> &'static [Species] {
        TURF
    }
    /// G-A's geometry; near, each blade bent along +x by the wave at its spot times the
    /// breeze, by height squared; mid, the cell's top brightened toward the tip colour on
    /// crests (a sheen, no geometry). In still air it is G-A.
    fn cells(&self, f: &FaceIn, _: &Neighbours, level: Level, env: &Env<'_>, out: &mut Vec<Cell>) {
        let wind = env.wind.max(0.0);
        match level {
            Level::Near => {
                for b in ga_blades(f) {
                    let x = f.site.x as f32 + (b.at.0 as f32 + 0.5) / NEAR as f32;
                    let z = f.site.z as f32 + (b.at.1 as f32 + 0.5) / NEAR as f32;
                    blade_cells(f, &b, GD_BEND * wind * gd_wave(x, z, env.seconds), out);
                }
            }
            Level::Mid => {
                let w = gd_wave(f.site.x as f32 + 0.5, f.site.z as f32 + 0.5, env.seconds);
                ga_mid(f, (GD_SHEEN * wind * w).min(1.0), out);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// G-E low turf with seed heads

/// The mat's height in eighths.
pub const GE_MAT: i32 = 2;
/// A face carries seed heads when its parcel holds this share of a whole package.
pub const GE_NEAR_PACKAGE: f32 = 0.75;
/// Stalks per face with heads (1..=GE_STALKS) and their height range in eighths.
pub const GE_STALKS: u64 = 2;
pub const GE_STALK_LOW: i32 = 10;
pub const GE_STALK_HIGH: i32 = 16;

pub struct SeedHeads;
pub static GE: SeedHeads = SeedHeads;

/// Whether a face shows seed heads.
pub fn ge_heads(f: &FaceIn) -> bool {
    f.parcel >= GE_NEAR_PACKAGE
}

impl CoverLook for SeedHeads {
    fn name(&self) -> &'static str {
        "G-E"
    }
    fn title(&self) -> &'static str {
        "low turf with seed heads"
    }
    fn species(&self) -> &'static [Species] {
        TURF
    }
    /// Near: a mat two eighths deep over the covered share of the face's 64 spots, and
    /// where the parcel is near a whole package 1-2 stalks one eighth wide, 10-16 eighths
    /// tall, each topped by a 2x2x2-eighth head in heart ice (straw when cured). Mid: one
    /// cell where cover passes its draw, its colour pale (the tip colour) on a face with
    /// heads.
    fn cells(&self, f: &FaceIn, _: &Neighbours, level: Level, _: &Env<'_>, out: &mut Vec<Cell>) {
        let heads = ge_heads(f);
        match level {
            Level::Near => {
                let mut d = Draws::new(f.site, 0xE1);
                let cover = f.cover.clamp(0.0, 1.0);
                for s in 0..64 {
                    if d.unit() < cover {
                        for y in 0..GE_MAT {
                            out.push(Cell { at: [s % NEAR, y, s / NEAR], rgb: body(f) });
                        }
                    }
                }
                if heads {
                    let n = 1 + d.below(GE_STALKS);
                    for _ in 0..n {
                        let (x, z) = (d.below(7) as i32, d.below(7) as i32);
                        let h = GE_STALK_LOW + d.below((GE_STALK_HIGH - GE_STALK_LOW + 1) as u64) as i32;
                        for y in GE_MAT..h - 2 {
                            out.push(Cell { at: [x, y, z], rgb: body(f) });
                        }
                        let head = if f.cured { f.colours.straw } else { f.colours.heart };
                        for y in h - 2..h {
                            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                                out.push(Cell { at: [x + dx, y, z + dz], rgb: head });
                            }
                        }
                    }
                }
            }
            Level::Mid => mid_cell(f, f.cover, 0xE2, out, |_| if heads { tip(f) } else { body(f) }),
        }
    }
}

#[cfg(test)]
#[path = "cover_looks_grass_tests.rs"]
mod tests;
