//! Weathering: the shared hydraulic erosion ([`crate::erosion::erode`]) run over the stack's
//! ground, after Stack and before the water table is set, so edges read as worn rock.
//!
//! A veneer of loose material is laid over the rock first; erosion slides it off the risers
//! into talus at their feet and carries it down the drainage. Hardness is read where the
//! water cuts: the top `erosion_cap_m` of every storey and outcrop is hard **caprock**, so
//! cliffs and treads stand; below it the layer table decides, its soft beds (the same beds
//! the carve undercuts) wearing into gullies and rounded lips. Ramp corridors are hard.
//! Where the land stands sheer ([`super::stack::Field::sheer`]) the caprock runs deeper
//! (toward `sheer_cap_m`) and the rock under it is harder (toward `sheer_rock_hardness`), so
//! those faces keep their edges; the soft country weathers as before.
//! The torus wraps both ways in every pass.
use super::StackRecipe;
use super::carve::soft_bed;
use super::stack::Field;
use crate::generate::{Budget, Heightfield};

/// What weathering moved, m³.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Eroded {
    pub removed_m3: f64,
    pub deposited_m3: f64,
    pub in_transport_m3: f64,
}

/// The bed table's dip and wander at each column, m: one definition of the beds for
/// erosion and the carve.
pub fn bed_warp(f: &Field, r: &StackRecipe, seed: u64) -> Vec<f64> {
    let g = f.geo;
    (0..g.w * g.d)
        .map(|i| {
            let p = g.local(i);
            r.bed_warp_m * g.plane.noise(p[0], p[1], r.bed_wavelength_m, seed ^ 0x4245_4453)
        })
        .collect()
}

/// The hardness the water meets at height `at_m` over a column whose designed top is
/// `top_m`: protected ground is hardest, a mass's caprock next, then the layer table. The
/// soft country's (sheerness 0) hardness; [`hardness_at`] for any sheerness.
pub fn hardness(r: &StackRecipe, protected: bool, on_mass: bool, top_m: f64, at_m: f64, warp_m: f64) -> f64 {
    hardness_at(r, protected, on_mass, top_m, at_m, warp_m, 0.0)
}

/// [`hardness`] where the land stands `sheer` (0..1): the caprock's depth runs from
/// `erosion_cap_m` to `sheer_cap_m` and the plain rock's hardness from
/// `erosion_rock_hardness` to `sheer_rock_hardness`.
pub fn hardness_at(r: &StackRecipe, protected: bool, on_mass: bool, top_m: f64, at_m: f64, warp_m: f64, sheer: f64) -> f64 {
    let sheer = sheer.clamp(0.0, 1.0);
    let cap_m = r.erosion_cap_m + (r.sheer_cap_m - r.erosion_cap_m) * sheer;
    if protected {
        1.0
    } else if on_mass && at_m > top_m - cap_m {
        r.erosion_cap_hardness
    } else if soft_bed(r, at_m, warp_m) {
        r.erosion_soft_bed_hardness
    } else {
        r.erosion_rock_hardness + (r.sheer_rock_hardness - r.erosion_rock_hardness) * sheer
    }
}

/// Weather the field in place: `ground` becomes the worn surface and `loose` the material
/// left lying on the rock.
pub fn weather(f: &mut Field, r: &StackRecipe, seed: u64) -> Eroded {
    let g = f.geo;
    let n = g.w * g.d;
    if r.erosion.iterations == 0 || n == 0 {
        return Eroded::default();
    }
    let floor = 2.0 * g.v;
    let top = f.ground.clone();
    let warp = bed_warp(f, r, seed);
    let mantle: Vec<f64> =
        (0..n).map(|i| if f.protect[i] { 0.0 } else { r.erosion_mantle_m.min((top[i] - floor).max(0.0)) }).collect();
    let mut field = Heightfield {
        width: g.w,
        depth: g.d,
        cell_m: g.v,
        circumference_m: g.extent[0],
        wrap_z: true,
        bedrock_m: (0..n).map(|i| top[i] - mantle[i]).collect(),
        sediment_m: mantle,
        hardness: vec![0.0; n],
        discharge: vec![0.0; n],
        spill_m: top.clone(),
        hard_cap: vec![false; n],
        pool_rock: vec![i32::MAX; n],
        pool_spill: vec![i32::MIN; n],
        budget: Budget::default(),
    };
    let (protect, mass_of, sheer, w) = (&f.protect, &f.mass_of, &f.sheer, g.w);
    crate::erosion::erode(&mut field, &r.erosion, r.erosion_soft_line, |x, z, at_m| {
        let i = z * w + x;
        hardness_at(r, protect[i], mass_of[i] != u16::MAX, top[i], at_m, warp[i], sheer.get(i).copied().unwrap_or(0.0))
    });
    for i in 0..n {
        let rock = field.bedrock_m[i].max(floor);
        let loose = field.sediment_m[i].max(0.0);
        f.ground[i] = rock + loose;
        f.loose[i] = loose;
    }
    let a = g.v * g.v;
    let b = field.budget;
    Eroded {
        removed_m3: (b.removed_bedrock_m + b.removed_sediment_m) * a,
        deposited_m3: b.deposited_m * a,
        in_transport_m3: b.in_transport_m * a,
    }
}
