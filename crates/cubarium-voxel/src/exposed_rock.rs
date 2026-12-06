//! **Exposed rock** (ROCK-TERRAIN; Wrysk, 2026-12-05: "yeah add exposed rock to the
//! terrain"): a finishing pass over whatever terrain a generator built, which bares the rock
//! where the land's shape says soil would not stay. Four ways, each with its own amount, all
//! zero by default, and a world that asks for none of them is the world its generator built,
//! cell for cell (the pass does not run).
//!
//! - **Crests** ([`ExposedRock::crests`]): ground standing above the ground around it, the
//!   summits, spire tops and the crest at the back wall, where rain and wind strip soil.
//! - **Ledges** ([`ExposedRock::ledges`]): the lip of every cliff, a band back from the edge,
//!   where the soil slumps over it.
//! - **Scree** ([`ExposedRock::scree`]): the foot of every cliff, a band out from the wall,
//!   where broken rock falls and lies.
//! - **Outcrops** ([`ExposedRock::outcrops`]): knobs and patches of rock out of open ground,
//!   on rises rather than in hollows (soil gathers in hollows), their cores one voxel proud of
//!   the ground where that hides nothing from the fixed camera.
//!
//! Only the **skyline** is touched, the topmost solid of each column, open to the sky: hall
//! floors, the lake's and the pools' beds, and ground within [`SHORE_M`] of the water line
//! keep what they were built with. Baring a column turns its top run of soil into rock; the
//! ground's shape is unchanged except for the outcrops' raised cores. Which way, how much and
//! how it looks are Wrysk's calls; nothing is on unless a config asks.

use serde::{Deserialize, Serialize};

use crate::noise::Plane;
use crate::{Config, Material, World};

/// `[world.exposed_rock]`: how much of each way of baring rock a new world gets, each
/// `0..=1`, `0` none. Read when a world is generated and never again: a saved world keeps the
/// ground it was built with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExposedRock {
    /// Bare crests and summits. A summit is ground nothing within [`CREST_RADIUS_M`] stands
    /// more than [`crest_tolerance_m`] above (0 at a little, 0.5 m at `1`) that itself
    /// stands at least [`crest_rise_m`] (1 m at a little, 0.25 m at `1`) above the mean
    /// ground within that radius: it loses its soil. A plain is no summit, and a terrace
    /// with the next one rising behind it is none either.
    pub crests: f64,
    /// Bare cliff-top ledges. Ground within [`ledge_band_m`] (one voxel at a little,
    /// 0.375 m at `1`) of a drop of at least [`cliff_m`] (1.5 m at a little, 0.75 m at `1`)
    /// loses its soil.
    pub ledges: f64,
    /// Bare scree at cliff feet. Ground within [`scree_band_m`] (one voxel at a little,
    /// 0.5 m at `1`) of a wall at least [`cliff_m`] higher loses its soil.
    pub scree: f64,
    /// Rock outcrops in open ground. The share of the open ground above the shore (a quarter
    /// at `1`) that a patchy field, raised on rises and lowered in hollows, picks: those
    /// columns lose their soil, and the highest-scoring third of them stand one voxel proud
    /// where the fixed camera allows.
    pub outcrops: f64,
}

impl ExposedRock {
    /// Whether every amount is zero: the pass does nothing, and the config writes no key.
    pub fn is_none(&self) -> bool {
        self.crests == 0.0 && self.ledges == 0.0 && self.scree == 0.0 && self.outcrops == 0.0
    }
}

/// The ground a crest is measured against, metres: the highest and the mean skyline
/// within this distance.
pub const CREST_RADIUS_M: f64 = 2.0;
/// Ground within this height of the water line keeps its soil: the shore, metres.
pub const SHORE_M: f64 = 0.25;
/// The outcrop field's two wavelengths, metres: the patches, and their ragged edges.
const OUTCROP_WAVELENGTHS_M: [f64; 2] = [1.25, 0.4];
/// How strongly standing above (or below) the ground around lifts (or sinks) an outcrop's
/// score, per metre of rise, against the field's roughly `-1..1`.
const OUTCROP_RISE_WEIGHT: f64 = 0.6;
/// The share of the open ground outcrops cover at an amount of `1`.
const OUTCROP_SHARE_MAX: f64 = 0.25;
/// The share of the outcrop columns, by score, whose core stands one voxel proud.
const OUTCROP_RAISED_SHARE: f64 = 1.0 / 3.0;
/// The outcrop field's own stream, so it never repeats another generator's noise.
const STREAM: u64 = 0x524F_434B_5445_5252;

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// The least rise over the mean ground around that makes a crest at `amount`, metres.
pub fn crest_rise_m(amount: f64) -> f64 {
    lerp(1.0, 0.25, amount.clamp(0.0, 1.0))
}

/// How far below the highest ground around a crest may stand at `amount`, metres.
pub fn crest_tolerance_m(amount: f64) -> f64 {
    lerp(0.0, 0.5, amount.clamp(0.0, 1.0))
}

/// The least drop that makes a cliff at `amount` (the ledges' and the scree's), metres.
pub fn cliff_m(amount: f64) -> f64 {
    lerp(1.5, 0.75, amount.clamp(0.0, 1.0))
}

/// How far back from a cliff's lip the ledge is bare at `amount`, metres.
pub fn ledge_band_m(amount: f64, voxel_m: f64) -> f64 {
    lerp(voxel_m, 0.375_f64.max(voxel_m), amount.clamp(0.0, 1.0))
}

/// How far out from a cliff's foot the scree lies at `amount`, metres.
pub fn scree_band_m(amount: f64, voxel_m: f64) -> f64 {
    lerp(voxel_m, 0.5_f64.max(voxel_m), amount.clamp(0.0, 1.0))
}

/// What the pass did: skyline columns bared by each way (a column two ways pick counts
/// under each), columns bared in all, soil cells turned to rock, and outcrop cores raised.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exposed {
    pub crests: usize,
    pub ledges: usize,
    pub scree: usize,
    pub outcrops: usize,
    pub columns: usize,
    pub soil_to_rock: usize,
    pub raised: usize,
}

/// Bare the rock `world.config.exposed_rock` asks for. Nothing happens when it asks for
/// none. Deterministic: the same terrain and settings give the same cells.
pub fn expose(world: &mut World) -> Exposed {
    let c = world.config.clone();
    let s = c.exposed_rock;
    if s.is_none() {
        return Exposed::default();
    }
    // A raised lake's bowl and the ground round it keep their soil, as the main lake's do.
    let plane = c.width as usize * c.depth as usize;
    let mut keep = vec![false; plane];
    let reach = (SHORE_M / c.voxel_m).round().max(1.0) as i64;
    for extent in crate::raised::extents(world).into_iter().flatten() {
        for cell in extent.cells {
            let (x, z) = ((cell % plane) as i64 % i64::from(c.width), (cell % plane) as i64 / i64::from(c.width));
            for dz in -reach..=reach {
                for dx in -reach..=reach {
                    if let Some(j) = c.index_at(x + dx, 0, z + dz) {
                        keep[j] = true;
                    }
                }
            }
        }
    }
    // Pools: wherever the founding pours water besides the lake, the ground under it and the
    // shore just above its water line keep what they were built with too.
    for (i, line) in pool_lines(world).into_iter().enumerate() {
        if line == i32::MIN {
            continue;
        }
        let (x, z) = (i as i64 % i64::from(c.width), i as i64 / i64::from(c.width));
        let top = (0..c.height).rev().find(|&y| world.material[c.index(x, y, z as u32)].is_solid());
        if top.is_some_and(|t| (t as i32) < line - 1 + (SHORE_M / c.voxel_m).round() as i32) {
            keep[i] = true;
        }
    }
    let datum = lake_line(world);
    let material = std::sync::Arc::make_mut(&mut world.material);
    expose_in(&c, &s, material, datum, &keep)
}

/// The row above the lake's water, as the founding fills it ([`crate::hydrate::hydrate`]
/// fills the lake to the rows under it, and floods every open basin under it on a lake
/// joined to the aquifer): the datum a terrarium or a planned map names, or else the
/// outlet's row, which a staged or ridge world seats one row above the water it holds back.
fn lake_line(world: &World) -> Option<u32> {
    world.lake_datum_y.or(world.outlet_cell.map(|(_, y, _)| y))
}

/// For each column (`z * width + x`), the highest water line (the row above the water) of
/// a pool the founding may fill within [`SHORE_M`] of it, or `i32::MIN` for none. The
/// founding ([`crate::hydrate::hydrate`]) pours a recipe's inventory into every basin it
/// has not filled as the lake by catchment share, up to each basin's spill row; a planned
/// map's secondary bowls start dry, and a world without a water recipe (a ridge, a
/// hand-built terrain) is poured nothing. A basin that never spills (a closed ring holding
/// the lake) is the lake's, and [`lake_line`] places its water.
fn pool_lines(world: &World) -> Vec<i32> {
    let c = &world.config;
    let plane = c.width as usize * c.depth as usize;
    let mut lines = vec![i32::MIN; plane];
    if c.landform.water().is_none() || matches!(c.landform, crate::Landform::Planned(_)) {
        return lines;
    }
    let reach = (SHORE_M / c.voxel_m).round().max(1.0) as i64;
    let mut own = vec![i32::MIN; plane];
    for b in crate::hydrate::basins(world) {
        if b.spill_y >= c.height {
            continue;
        }
        for &cell in &b.cells {
            let k = cell % plane;
            own[k] = own[k].max(b.spill_y as i32);
        }
    }
    for (k, &line) in own.iter().enumerate() {
        if line == i32::MIN {
            continue;
        }
        let (x, z) = (k as i64 % i64::from(c.width), k as i64 / i64::from(c.width));
        for dz in -reach..=reach {
            for dx in -reach..=reach {
                if let Some(j) = c.index_at(x + dx, 0, z + dz) {
                    lines[j] = lines[j].max(line);
                }
            }
        }
    }
    lines
}

/// [`expose`] over a material array: `datum` is the row above the lake's water, when the
/// generator named one, and `keep` marks columns (`z * width + x`) left as built (empty:
/// none).
pub fn expose_in(c: &Config, s: &ExposedRock, material: &mut [Material], datum: Option<u32>, keep: &[bool]) -> Exposed {
    let mut out = Exposed::default();
    if s.is_none() {
        return out;
    }
    let (w, h, d) = (c.width as i64, c.height as i32, c.depth as i64);
    let vm = c.voxel_m;
    let wraps_z = c.topology.wraps_z();
    let col = |x: i64, z: i64| -> Option<usize> {
        let x = x.rem_euclid(w);
        let z = if wraps_z {
            z.rem_euclid(d)
        } else if (0..d).contains(&z) {
            z
        } else {
            return None;
        };
        Some((z * w + x) as usize)
    };
    let n = (w * d) as usize;
    // The skyline: each column's topmost solid row, -1 for an empty column.
    let top: Vec<i32> = (0..n)
        .map(|i| {
            let (x, z) = (i as i64 % w, i as i64 / w);
            (0..h)
                .rev()
                .find(|&y| material[c.index(x, y as u32, z as u32)].is_solid())
                .unwrap_or(-1)
        })
        .collect();
    // Columns that may be bared: soil on top, room above, clear of the shore.
    let shore = datum.map_or(i32::MIN, |dy| dy as i32 - 1 + (SHORE_M / vm).round() as i32);
    let open: Vec<bool> = (0..n)
        .map(|i| {
            let (x, z) = (i as i64 % w, i as i64 / w);
            let t = top[i];
            !keep.get(i).copied().unwrap_or(false)
                && t >= 1
                && t + 1 < h
                && t >= shore
                && material[c.index(x, t as u32, z as u32)] == Material::Soil
        })
        .collect();
    // Each open column's rise over the mean skyline within the crest radius, and how far
    // the highest skyline within it stands over the column, voxels.
    let r = (CREST_RADIUS_M / vm).round().max(1.0) as i64;
    let disc: Vec<(i64, i64)> = (-r..=r)
        .flat_map(|dz| (-r..=r).map(move |dx| (dx, dz)))
        .filter(|&(dx, dz)| dx * dx + dz * dz <= r * r)
        .collect();
    let needs_rise = s.crests > 0.0 || s.outcrops > 0.0;
    let (rise, below_max): (Vec<f64>, Vec<i32>) = (0..n)
        .map(|i| {
            if !needs_rise || !open[i] {
                return (0.0, 0);
            }
            let (x, z) = (i as i64 % w, i as i64 / w);
            let (mut sum, mut k, mut high) = (0.0, 0.0, top[i]);
            for &(dx, dz) in &disc {
                if let Some(j) = col(x + dx, z + dz)
                    && top[j] >= 0
                {
                    sum += f64::from(top[j]);
                    k += 1.0;
                    high = high.max(top[j]);
                }
            }
            (f64::from(top[i]) - sum / k, high - top[i])
        })
        .unzip();
    // Within `band` voxels of a column `cliff` voxels lower (`down`) or higher (`!down`).
    let near_cliff = |i: usize, band_m: f64, cliff_m: f64, down: bool| -> bool {
        let b = (band_m / vm).round().max(1.0);
        let cliff = (cliff_m / vm).round().max(1.0) as i32;
        let reach = b as i64;
        let (x, z) = (i as i64 % w, i as i64 / w);
        for dz in -reach..=reach {
            for dx in -reach..=reach {
                if (dx * dx + dz * dz) as f64 > (b + 0.5) * (b + 0.5) {
                    continue;
                }
                let Some(j) = col(x + dx, z + dz) else { continue };
                let step = if down { top[i] - top[j] } else { top[j] - top[i] };
                if step >= cliff {
                    return true;
                }
            }
        }
        false
    };
    let mut bare = vec![false; n];
    if s.crests > 0.0 {
        let need = crest_rise_m(s.crests) / vm;
        let tolerance = (crest_tolerance_m(s.crests) / vm).round() as i32;
        for i in 0..n {
            if open[i] && rise[i] >= need && below_max[i] <= tolerance {
                bare[i] = true;
                out.crests += 1;
            }
        }
    }
    if s.ledges > 0.0 {
        let (band, cliff) = (ledge_band_m(s.ledges, vm), cliff_m(s.ledges));
        for i in 0..n {
            if open[i] && near_cliff(i, band, cliff, true) {
                bare[i] = true;
                out.ledges += 1;
            }
        }
    }
    if s.scree > 0.0 {
        let (band, cliff) = (scree_band_m(s.scree, vm), cliff_m(s.scree));
        for i in 0..n {
            if open[i] && near_cliff(i, band, cliff, false) {
                bare[i] = true;
                out.scree += 1;
            }
        }
    }
    let mut raise: Vec<usize> = Vec::new();
    if s.outcrops > 0.0 {
        let plane = Plane::of(c);
        let seed = c.seed ^ STREAM;
        let mut scored: Vec<(f64, usize)> = (0..n)
            .filter(|&i| open[i])
            .map(|i| {
                let (x, z) = (i as i64 % w, i as i64 / w);
                let (xm, zm) = ((x as f64 + 0.5) * vm, (z as f64 + 0.5) * vm);
                let [a, b] = OUTCROP_WAVELENGTHS_M;
                let field = 0.75 * plane.noise(xm, zm, a, seed) + 0.25 * plane.noise(xm, zm, b, seed ^ 1);
                let lift = OUTCROP_RISE_WEIGHT * (rise[i] * vm).clamp(-1.0, 1.0);
                (field + lift, i)
            })
            .collect();
        // Highest score first; a tie goes to the lower column index, so the pick is the
        // same on every run.
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let take = ((scored.len() as f64) * OUTCROP_SHARE_MAX * s.outcrops.clamp(0.0, 1.0)).round() as usize;
        let proud = ((take as f64) * OUTCROP_RAISED_SHARE).round() as usize;
        for (k, &(_, i)) in scored.iter().take(take).enumerate() {
            bare[i] = true;
            out.outcrops += 1;
            if k < proud {
                raise.push(i);
            }
        }
        raise.sort_unstable();
    }
    // Bare: the column's top run of soil becomes rock.
    for i in 0..n {
        if !bare[i] {
            continue;
        }
        out.columns += 1;
        let (x, z) = (i as i64 % w, i as i64 / w);
        let mut y = top[i];
        while y >= 1 {
            let k = c.index(x, y as u32, z as u32);
            if material[k] != Material::Soil {
                break;
            }
            material[k] = Material::Rock;
            out.soil_to_rock += 1;
            y -= 1;
        }
    }
    // Raise the proudest outcrop cores by a voxel of rock: never in a channel (a column
    // with higher ground on both sides along either axis, where a stream would be dammed),
    // never more than a voxel below a neighbour, and on a ring only where the new cell hides
    // no floor behind it that the fixed camera saw before.
    let mut top = top;
    for i in raise {
        let (x, z) = (i as i64 % w, i as i64 / w);
        let t = top[i];
        if t + 2 >= h {
            continue;
        }
        let higher = |dx: i64, dz: i64| col(x + dx, z + dz).is_some_and(|j| top[j] > t);
        let channel = (higher(-1, 0) && higher(1, 0)) || (higher(0, -1) && higher(0, 1));
        let steep = [(-1, 0), (1, 0), (0, -1), (0, 1)]
            .iter()
            .any(|&(dx, dz)| col(x + dx, z + dz).is_some_and(|j| top[j] > t + 1));
        if channel || steep {
            continue;
        }
        if !wraps_z && hides_a_floor(c, material, x, z, t + 1) {
            continue;
        }
        material[c.index(x, (t + 1) as u32, z as u32)] = Material::Rock;
        top[i] = t + 1;
        out.raised += 1;
    }
    out
}

/// Whether a solid at `(x, y1, z1)` would hide, from the fixed view's camera, a floor
/// behind it that no nearer solid hid already ([`crate::generate::allowed_drop`]: a nearer
/// top at or above `2 * (y1 - y2) >= z2 - z1` hides the farther one).
fn hides_a_floor(c: &Config, material: &[Material], x: i64, z1: i64, y1: i32) -> bool {
    let (h, d) = (c.height as i32, c.depth as i64);
    let solid = |y: i32, z: i64| material[c.index(x, y as u32, z as u32)].is_solid();
    for z2 in z1 + 1..d {
        let dz = (z2 - z1) as i32;
        // Floors this far back that a solid at y1 hides: y2 <= y1 - ceil(dz / 2).
        let reach = y1 - (dz + 1) / 2;
        if reach < 0 {
            break;
        }
        for y2 in 0..=reach.min(h - 2) {
            if !(solid(y2, z2) && !solid(y2 + 1, z2)) {
                continue;
            }
            // Already hidden by a solid nearer than z1 in the old ground, or by this
            // column's own old top (y1 - 1)?
            let hidden_before = (0..z2).any(|z0| {
                let k = (z2 - z0) as i32;
                let need = y2 + (k + 1) / 2;
                need < h && (need..h).any(|y| solid(y, z0))
            });
            if !hidden_before {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    //! The mechanism on hand-built ground with hand-worked answers, and on the small
    //! terrarium: nothing asked is nothing changed, more asked is more rock, a seed is a
    //! world. No tuned count is pinned.
    use super::*;
    use crate::{Landform, Terrarium, Topology};

    const VM: f64 = 0.125;

    fn config(topology: Topology) -> Config {
        Config { width: 32, height: 32, depth: 24, voxel_m: VM, topology, ..Config::default() }
    }

    /// Ground whose skyline is `top(x, z)`: bedrock at the foot, rock, then two voxels of
    /// soil on top.
    fn ground(c: &Config, top: impl Fn(i64, i64) -> i32) -> Vec<Material> {
        let mut m = vec![Material::Air; c.cells()];
        for z in 0..i64::from(c.depth) {
            for x in 0..i64::from(c.width) {
                let t = top(x, z);
                for y in 0..=t {
                    m[c.index(x, y as u32, z as u32)] = if y == 0 {
                        Material::Bedrock
                    } else if y > t - 2 {
                        Material::Soil
                    } else {
                        Material::Rock
                    };
                }
            }
        }
        m
    }

    /// The columns whose skyline cell is rock, as `(x, z)`.
    fn bare(c: &Config, m: &[Material]) -> Vec<(i64, i64)> {
        let mut out = Vec::new();
        for z in 0..i64::from(c.depth) {
            for x in 0..i64::from(c.width) {
                let top = (0..c.height).rev().find(|&y| m[c.index(x, y, z as u32)].is_solid()).unwrap();
                if m[c.index(x, top, z as u32)] == Material::Rock {
                    out.push((x, z));
                }
            }
        }
        out
    }

    fn only(f: impl Fn(&mut ExposedRock)) -> ExposedRock {
        let mut s = ExposedRock::default();
        f(&mut s);
        s
    }

    /// A terrace: low ground (top 4) in front, and from row 12 back a plateau 12 voxels
    /// (1.5 m, a cliff at every amount) higher.
    fn terrace(z: i64) -> i32 {
        if z < 12 { 4 } else { 16 }
    }

    #[test]
    fn nothing_asked_changes_nothing() {
        let c = config(Topology::Ring);
        let before = ground(&c, |_, z| terrace(z));
        let mut m = before.clone();
        assert_eq!(expose_in(&c, &ExposedRock::default(), &mut m, None, &[]), Exposed::default());
        assert!(m == before);
        // The generator's own terrain, cell for cell, when the config asks for none.
        let t = Terrarium::preset("terrarium-small").unwrap();
        let c = Config { width: 160, height: 72, depth: 24, voxel_m: VM, seed: 5, landform: Landform::Terrarium(t), ..Config::default() };
        let mut plain = World::empty(c.clone());
        crate::terrarium::build(&mut plain, &t);
        let mut generated = World::empty(c);
        crate::generate::landform(&mut generated);
        assert!(plain.material == generated.material, "the default pass changed the terrarium's cells");
    }

    #[test]
    fn a_ledge_is_the_plateau_s_lip_and_scree_the_cliff_s_foot() {
        let c = config(Topology::Ring);
        // A little: the cliff needs 1.5 m (12 voxels, which this one is) and the band is one
        // voxel, so exactly the plateau's first row (z 12) and the ground's last (z 11).
        for (s, row) in [(only(|s| s.ledges = 0.001), 12), (only(|s| s.scree = 0.001), 11)] {
            let mut m = ground(&c, |_, z| terrace(z));
            let e = expose_in(&c, &s, &mut m, None, &[]);
            let want: Vec<(i64, i64)> = (0..32).map(|x| (x, row)).collect();
            let mut got = bare(&c, &m);
            got.sort_by_key(|&(x, z)| (z, x));
            assert_eq!(got, want, "{s:?}");
            assert_eq!(e.columns, 32);
            // The whole two-voxel soil cap of each turns to rock; nothing else moves.
            assert_eq!(e.soil_to_rock, 64);
            assert_eq!(e.raised, 0);
        }
        // At 1 the ledge is 0.375 m (three voxels) deep: rows 12 to 14, and nothing behind.
        let mut m = ground(&c, |_, z| terrace(z));
        expose_in(&c, &only(|s| s.ledges = 1.0), &mut m, None, &[]);
        let rows: std::collections::BTreeSet<i64> = bare(&c, &m).into_iter().map(|(_, z)| z).collect();
        assert_eq!(rows.into_iter().collect::<Vec<_>>(), vec![12, 13, 14]);
    }

    #[test]
    fn a_crest_is_the_knob_s_top_and_never_the_plain() {
        let c = config(Topology::Ring);
        // Flat ground at 4 with a 4 x 4 knob 12 voxels (1.5 m) up: the knob stands well over
        // a metre above the mean within 2 m and nothing near is higher, so it is a crest at
        // any amount; the plain stands over nothing, and the ground at the knob's foot has
        // the knob 1.5 m over it, past the most tolerance (0.5 m).
        let knob = |x: i64, z: i64| (14..18).contains(&x) && (10..14).contains(&z);
        for amount in [0.001, 0.5, 1.0] {
            let mut m = ground(&c, |x, z| if knob(x, z) { 16 } else { 4 });
            let e = expose_in(&c, &only(|s| s.crests = amount), &mut m, None, &[]);
            let mut got = bare(&c, &m);
            got.sort();
            let want: Vec<(i64, i64)> = (14..18).flat_map(|x| (10..14).map(move |z| (x, z))).collect();
            assert_eq!(got, want, "crests {amount}");
            assert_eq!(e.crests, 16);
        }
    }

    #[test]
    fn outcrops_take_their_share_of_open_ground_and_stand_proud_only_where_nothing_is_hidden() {
        // 768 open columns of flat ground: a quarter times the amount of them, rounded.
        for (amount, take) in [(1.0, 192), (0.5, 96)] {
            let c = config(Topology::Ring);
            let mut m = ground(&c, |_, _| 4);
            let e = expose_in(&c, &only(|s| s.outcrops = amount), &mut m, None, &[]);
            assert_eq!(e.outcrops, take);
            assert_eq!(bare(&c, &m).len(), take);
            // On a ring's flat ground a voxel raised anywhere hides the floor right behind it
            // (2 x 1 >= 1): none stands proud.
            assert_eq!(e.raised, 0);
            // On a torus there is no fixed view: cores stand proud, at most a third of them.
            let c = config(Topology::Torus);
            let mut m = ground(&c, |_, _| 4);
            let e = expose_in(&c, &only(|s| s.outcrops = amount), &mut m, None, &[]);
            assert!(e.raised > 0 && e.raised <= (take as f64 / 3.0).round() as usize, "{e:?}");
            let proud = m.iter().enumerate().filter(|&(i, &v)| c.coords(i).1 == 5 && v == Material::Rock).count();
            assert_eq!(proud, e.raised);
        }
    }

    #[test]
    fn the_shore_and_kept_columns_keep_their_soil() {
        let c = config(Topology::Ring);
        let all = ExposedRock { crests: 1.0, ledges: 1.0, scree: 1.0, outcrops: 1.0 };
        // Water standing in the rows below 4 (the datum): ground at 4 is within the shore.
        let before = ground(&c, |_, _| 4);
        let mut m = before.clone();
        assert_eq!(expose_in(&c, &all, &mut m, Some(4), &[]).columns, 0);
        assert!(m == before);
        // A kept column stays as built whatever is asked.
        let before = ground(&c, |_, z| terrace(z));
        let mut m = before.clone();
        let keep: Vec<bool> = (0..32 * 24).map(|i| i / 32 == 12).collect();
        expose_in(&c, &all, &mut m, None, &keep);
        assert!(bare(&c, &m).iter().all(|&(_, z)| z != 12));
        assert!(bare(&c, &m).iter().any(|&(_, z)| z == 11));
    }

    /// A pool the founding fills keeps its bed and the shore over its brim. A torus plateau
    /// (skyline 16) draining to low ground at the back, with a pit sunk to 6 in `x, z`
    /// 12..20: a perched basin brimming at row 16
    /// (spill 17). Under a recipe with water, the founding pours a share into it, so with
    /// every way at 1 no column within two voxels (0.25 m) of the pit changes, while the
    /// plateau beyond is bared; a world with no water recipe (`Ridge`) pours none and bares
    /// the pit's lip.
    #[test]
    fn a_pool_the_founding_fills_keeps_its_bed_and_shore() {
        let all = ExposedRock { crests: 1.0, ledges: 1.0, scree: 1.0, outcrops: 1.0 };
        let pit = |x: i64, z: i64| (12..20).contains(&x) && (12..20).contains(&z);
        let near = |x: i64, z: i64| (10..22).contains(&x) && (10..22).contains(&z);
        let mut near_bared = Vec::new();
        for landform in [Landform::Staged(crate::Recipe::DEFAULT), Landform::Ridge] {
            let c = Config { width: 32, height: 32, depth: 32, landform, exposed_rock: all, ..config(Topology::Torus) };
            // Low ground at the back (rows 26..32, skyline 3) is where the plateau drains, so
            // the pit is a perched pool spilling at its brim, not the world's lowest basin.
            let ground = ground(&c, |x, z| if pit(x, z) { 6 } else if z >= 26 { 3 } else { 16 });
            let mut world = World::from_terrain(c.clone(), ground.clone()).unwrap();
            expose(&mut world);
            let changed = |x: i64, z: i64| (0..c.height).any(|y| world.material[c.index(x, y, z as u32)] != ground[c.index(x, y, z as u32)]);
            let all_cols = (0..32).flat_map(|z| (0..32).map(move |x| (x, z)));
            assert!(all_cols.clone().any(|(x, z)| !near(x, z) && changed(x, z)), "fixture: the plateau is bared");
            near_bared.push(all_cols.filter(|&(x, z)| near(x, z) && changed(x, z)).count());
        }
        assert_eq!(near_bared[0], 0, "a pool's bed or shore was bared");
        assert!(near_bared[1] > 0, "fixture: with no water poured the pit's lip is bared");
    }

    #[test]
    fn the_settings_are_set_by_name_written_only_when_asked_and_kept_by_a_save() {
        // A config that asks for none writes no key: configs and saves read as before.
        let plain = toml::to_string(&Config::default()).unwrap();
        assert!(!plain.contains("exposed_rock"), "{plain}");
        // `--set` reaches a leaf of the table the default leaves out; the rest stay 0.
        let mut c = Config::default();
        crate::registry::world().set(&mut c, "world.exposed_rock.ledges", toml::Value::Float(0.5)).unwrap();
        assert_eq!(c.exposed_rock, only(|s| s.ledges = 0.5));
        // Out of range is refused by name.
        let mut bad = Config::default();
        let e = crate::registry::world().set(&mut bad, "world.exposed_rock.crests", toml::Value::Float(1.5)).unwrap_err();
        assert!(e.contains("world.exposed_rock.crests"), "{e}");
        // A `[world]` table names it plainly.
        let mut table: toml::Table = "[landform]\npreset = \"terrarium-small\"\n[exposed_rock]\noutcrops = 1.0\n".parse().unwrap();
        table.insert("voxel_m".into(), toml::Value::Float(VM));
        let read = crate::world_config_from_table(table).unwrap();
        assert_eq!(read.exposed_rock, only(|s| s.outcrops = 1.0));
        // A save's config document keeps it, and an old document without it reads as none.
        let doc = crate::savedoc::to_doc(&c);
        let (back, _) = crate::savedoc::from_doc_skipping(&doc, &Config::default(), crate::config::SKIPPED_FIELDS).unwrap();
        assert_eq!(back.exposed_rock, c.exposed_rock);
        let old = crate::savedoc::to_doc(&Config::default());
        let (back, _) = crate::savedoc::from_doc_skipping(&old, &Config::default(), crate::config::SKIPPED_FIELDS).unwrap();
        assert!(back.exposed_rock.is_none());
    }

    /// The small terrarium at a seed with these settings: its rock skyline columns.
    fn small(seed: u64, s: ExposedRock) -> (World, usize) {
        let t = Terrarium::preset("terrarium-small").unwrap();
        let c = Config { width: 160, height: 72, depth: 24, voxel_m: VM, seed, exposed_rock: s, landform: Landform::Terrarium(t), ..Config::default() };
        let mut w = World::empty(c.clone());
        crate::generate::landform(&mut w);
        let n = bare(&c, &w.material).len();
        (w, n)
    }

    #[test]
    fn more_asked_is_more_bare_rock_and_a_seed_is_one_world() {
        let (_, today) = small(2, ExposedRock::default());
        for set in [|s: &mut ExposedRock, a| s.crests = a, |s: &mut ExposedRock, a| s.ledges = a, |s: &mut ExposedRock, a| s.scree = a, |s: &mut ExposedRock, a| s.outcrops = a] {
            let (_, half) = small(2, only(|s| set(s, 0.5)));
            let (_, full) = small(2, only(|s| set(s, 1.0)));
            assert!(today <= half && half <= full && today < full, "{today} {half} {full}");
        }
        let all = ExposedRock { crests: 0.5, ledges: 0.5, scree: 0.5, outcrops: 1.0 };
        let (a, _) = small(2, all);
        let (b, _) = small(2, all);
        assert!(a.material == b.material, "the same seed and settings built two worlds");
    }
}
