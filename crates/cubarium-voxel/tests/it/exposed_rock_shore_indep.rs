//! **ROCK-LOOK-TESTS, the pool shore rule, independent pass** (2026-12-05).
//! `cubarium_voxel::exposed_rock::expose` on generated worlds, against these requirements:
//!
//! 1. On a staged world with perched pools, no column that holds standing water after
//!    founding is bared, nor the shore band: ground within 0.25 m (horizontally) of standing
//!    water whose top lies less than 0.25 m above that water.
//! 2. The ridge generator's outlet lake keeps its bed and shore: ground whose top lies less
//!    than 0.25 m above the lake's line (the outlet's row: the outlet sits one row above the
//!    water it holds back) is not bared.
//! 3. Ground well away from any water is bared exactly as a pass with no water guard at all
//!    bares it (the guard is not over-broad); a planned map's dry bowls (closed hollows the
//!    founding leaves dry) are not guarded.
//!
//! Every world here is generated twice: without exposed rock (the ground the pass sees) and
//! with it; the guard-free reference is `expose_in` over the first with no lake line and no
//! kept columns. "Standing water" is `standing_depth_m` over 5 cm on a column's skyline in the
//! world as founded. No generated-world count is pinned: each fixture only has to contain
//! the case it tests (water perched above the lake, ground the guard-free pass would bare).

use cubarium_voxel::exposed_rock::{ExposedRock, expose_in};
use cubarium_voxel::hydrate::hydrate;
use cubarium_voxel::{Config, Landform, Material, Topology, World};

/// Crests, ledges and scree at 1: each column's pick depends only on the skyline around it
/// and on whether the column itself may be bared, so a guard that keeps one column cannot
/// move another's pick (outcrops take a share of the open ground, so they would).
const LOCAL: ExposedRock = ExposedRock { crests: 1.0, ledges: 1.0, scree: 1.0, outcrops: 0.0 };
const ALL: ExposedRock = ExposedRock { crests: 1.0, ledges: 1.0, scree: 1.0, outcrops: 1.0 };
const SHORE_M: f64 = 0.25;
const STANDING_M: f64 = 0.05;

/// One generator's world, as the pass sees it and as founded.
struct Case {
    c: Config,
    /// The generated ground without exposed rock, with it, and under the guard-free pass.
    before: Vec<Material>,
    guarded: Vec<Material>,
    unguarded: Vec<Material>,
    /// Each column's (`z * width + x`) skyline row, and its standing water's surface in
    /// metres (`None`: none deeper than 5 cm).
    top: Vec<i64>,
    water: Vec<Option<f64>>,
    /// Whether any cell of the column holds free water as founded (a cave or a hall under a
    /// roof included).
    damp: Vec<bool>,
    outlet: Option<(u32, u32, u32)>,
}

fn generated(c: &Config) -> Vec<Material> {
    let mut w = World::empty(c.clone());
    cubarium_voxel::generate::landform(&mut w);
    w.view().material.to_vec()
}

fn case(off: Config, ways: ExposedRock) -> Case {
    let before = generated(&off);
    let guarded = generated(&Config { exposed_rock: ways, ..off.clone() });
    let mut unguarded = before.clone();
    expose_in(&off, &ways, &mut unguarded, None, &[]);
    let founded = World::new(off.clone());
    assert!(founded.view().material == before.as_slice(), "fixture: the world founds the ground it generates");
    let view = founded.view();
    let (w, d) = (i64::from(off.width), off.depth);
    let mut top = Vec::new();
    let mut water = Vec::new();
    let mut damp = Vec::new();
    for z in 0..d {
        for x in 0..w {
            let t = (0..off.height).rev().find(|&y| before[off.index(x, y, z)].is_solid()).expect("fixture: no empty column");
            let depth = view.standing_depth_m(x, t, z);
            top.push(i64::from(t));
            water.push((depth > STANDING_M).then(|| f64::from(t + 1) * off.voxel_m + depth));
            damp.push((0..off.height).any(|y| view.free_at(x, y, z) > 0.0));
        }
    }
    Case { outlet: founded.outlet_cell(), c: off, before, guarded, unguarded, top, water, damp }
}

impl Case {
    fn n(&self) -> usize {
        self.top.len()
    }
    fn xz(&self, i: usize) -> (i64, i64) {
        let w = i64::from(self.c.width);
        (i as i64 % w, i as i64 / w)
    }
    /// Whether column `i` differs from the ground the pass saw in `m`.
    fn changed(&self, m: &[Material], i: usize) -> bool {
        let (x, z) = self.xz(i);
        (0..self.c.height).any(|y| self.before[self.c.index(x, y, z as u32)] != m[self.c.index(x, y, z as u32)])
    }
    /// The top of column `i`'s ground, metres.
    fn ground_m(&self, i: usize) -> f64 {
        (self.top[i] + 1) as f64 * self.c.voxel_m
    }
    /// The horizontal distance between two columns' centres, metres, across the wrap.
    fn apart_m(&self, i: usize, j: usize) -> f64 {
        let (w, d) = (i64::from(self.c.width), i64::from(self.c.depth));
        let ((xi, zi), (xj, zj)) = (self.xz(i), self.xz(j));
        let dx = (xi - xj).rem_euclid(w).min((xj - xi).rem_euclid(w));
        let dz = if self.c.topology.wraps_z() { (zi - zj).rem_euclid(d).min((zj - zi).rem_euclid(d)) } else { (zi - zj).abs() };
        ((dx * dx + dz * dz) as f64).sqrt() * self.c.voxel_m
    }
    fn wet(&self) -> Vec<usize> {
        (0..self.n()).filter(|&i| self.water[i].is_some()).collect()
    }
    /// Columns a pass must leave as built: standing water's columns, and the ground within
    /// 0.25 m of standing water whose top is less than 0.25 m above that water's surface.
    fn shore(&self) -> Vec<usize> {
        let wet = self.wet();
        let reach = (SHORE_M / self.c.voxel_m).floor() as i64;
        let (w, d) = (i64::from(self.c.width), i64::from(self.c.depth));
        let mut keep = vec![false; self.n()];
        for &i in &wet {
            keep[i] = true;
            let surface = self.water[i].unwrap();
            let (x, z) = self.xz(i);
            for dz in -reach..=reach {
                for dx in -reach..=reach {
                    let zz = z + dz;
                    let zz = if self.c.topology.wraps_z() { zz.rem_euclid(d) } else if (0..d).contains(&zz) { zz } else { continue };
                    let j = (zz * w + (x + dx).rem_euclid(w)) as usize;
                    if self.apart_m(i, j) <= SHORE_M + 1e-9 && self.ground_m(j) < surface + SHORE_M - 1e-9 {
                        keep[j] = true;
                    }
                }
            }
        }
        (0..self.n()).filter(|&i| keep[i]).collect()
    }
    /// Columns whose top stands at least `rise_m` over `line_m` and that lie farther than
    /// `away_m` from every column where water is or could stand: free water in any of its
    /// cells (under a roof too), or a closed hollow of the skyline (wet or dry, up to its brim).
    fn away(&self, line_m: f64, rise_m: f64, away_m: f64) -> Vec<usize> {
        let fill = self.flood();
        let water: Vec<usize> = (0..self.n()).filter(|&j| self.damp[j] || fill[j] > self.top[j]).collect();
        (0..self.n())
            .filter(|&i| self.ground_m(i) >= line_m + rise_m && water.iter().all(|&j| self.apart_m(i, j) > away_m))
            .collect()
    }
    /// The row water would fill each column to: a priority flood of the skyline from its
    /// lowest column, across the wrap (a ring's z walls stop it). A column lies in a closed
    /// hollow where this stands above its own top.
    fn flood(&self) -> Vec<i64> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let (w, d) = (i64::from(self.c.width), i64::from(self.c.depth));
        let mut level = vec![i64::MAX; self.n()];
        let start = (0..self.n()).min_by_key(|&i| self.top[i]).unwrap();
        level[start] = self.top[start];
        let mut heap = BinaryHeap::from([Reverse((level[start], start))]);
        while let Some(Reverse((l, i))) = heap.pop() {
            if l > level[i] {
                continue;
            }
            let (x, z) = self.xz(i);
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let zz = z + dz;
                let zz = if self.c.topology.wraps_z() { zz.rem_euclid(d) } else if (0..d).contains(&zz) { zz } else { continue };
                let j = (zz * w + (x + dx).rem_euclid(w)) as usize;
                let lj = l.max(self.top[j]);
                if lj < level[j] {
                    level[j] = lj;
                    heap.push(Reverse((lj, j)));
                }
            }
        }
        level
    }
}

/// A staged torus of 32 x 16 m: big enough that the default recipe's founding perches water
/// above its lake.
fn staged(seed: u64) -> Config {
    Config { width: 128, height: 48, depth: 64, voxel_m: 0.25, seed, topology: Topology::Torus, landform: Landform::Staged(cubarium_voxel::Recipe::DEFAULT), ..Config::default() }
}

fn ridge(seed: u64) -> Config {
    Config { width: 96, height: 48, depth: 32, voxel_m: 0.125, seed, landform: Landform::Ridge, ..Config::default() }
}

fn planned(seed: u64) -> Config {
    let mut s = cubarium_voxel::terrain_plan::Settings::default();
    s.random_translation = false;
    Config { width: 128, height: 64, depth: 128, voxel_m: 0.25, seed, topology: Topology::Torus, landform: Landform::Planned(s), ..Config::default() }
}

/// **Requirement 1.** A staged world (every way at 1) with standing water above its lake's
/// line (perched pools): no column under standing water and no column of the shore band
/// changes, though the guard-free pass bares some of them.
///
/// Catches: the pass reading no lake line on a generator that names its lake by its outlet
/// (the lake bed bared), the pools' beds or the ground at their brims bared, a shore band
/// measured from the bed instead of the water.
#[test]
fn a_staged_world_keeps_its_pools_beds_and_shores() {
    let k = case(staged(2), ALL);
    let outlet = k.outlet.expect("fixture: the staged generator names an outlet");
    let line_m = f64::from(outlet.1) * k.c.voxel_m;
    let wet = k.wet();
    let perched = wet.iter().filter(|&&i| k.water[i].unwrap() > line_m + SHORE_M).count();
    assert!(perched > 0, "fixture: no standing water above the lake's line ({line_m} m) of {} wet columns", wet.len());
    let shore = k.shore();
    let bared: Vec<(i64, i64, i64, Option<f64>)> = shore
        .iter()
        .filter(|&&i| k.changed(&k.guarded, i))
        .map(|&i| (k.xz(i).0, k.xz(i).1, k.top[i], k.water[i]))
        .collect();
    let unguarded = shore.iter().filter(|&&i| k.changed(&k.unguarded, i)).count();
    eprintln!("staged: {} wet ({perched} above the lake's line), {} in the shore band, {unguarded} of them bared with no guard, {} bared", wet.len(), shore.len(), bared.len());
    assert!(unguarded > 0, "fixture: the guard-free pass bares none of the beds and shores, so this world tests nothing");
    assert!(bared.is_empty(), "{} beds or shore columns bared (x, z, skyline, water surface m), e.g. {:?}", bared.len(), &bared[..bared.len().min(6)]);
}

/// **Requirement 2.** Ridge worlds (every way at 1): no column whose top is less than
/// 0.25 m above the outlet lake's line changes, nor any column under standing water; on at
/// least one seed the guard-free pass would have bared such ground.
///
/// Catches: the guard reading only a datum (which the ridge generator never names), so the
/// outlet lake's bed and shore are bared.
#[test]
fn the_ridge_outlet_lake_keeps_its_bed_and_shore() {
    let mut tested = 0;
    for seed in 1..=4u64 {
        let k = case(ridge(seed), ALL);
        let outlet = k.outlet.expect("fixture: the ridge generator names an outlet");
        let line_m = f64::from(outlet.1) * k.c.voxel_m;
        let mut kept: Vec<usize> = (0..k.n()).filter(|&i| k.ground_m(i) < line_m + SHORE_M - 1e-9).collect();
        kept.extend(k.shore());
        kept.sort_unstable();
        kept.dedup();
        let bared: Vec<(i64, i64, i64)> = kept.iter().filter(|&&i| k.changed(&k.guarded, i)).map(|&i| (k.xz(i).0, k.xz(i).1, k.top[i])).collect();
        let unguarded = kept.iter().filter(|&&i| k.changed(&k.unguarded, i)).count();
        eprintln!("ridge seed {seed}: outlet {outlet:?}, {} columns in the bed and shore, {unguarded} bared with no guard, {} bared", kept.len(), bared.len());
        assert!(bared.is_empty(), "ridge seed {seed}: {} bed or shore columns of the outlet lake (line {line_m} m) bared (x, z, skyline), e.g. {:?}", bared.len(), &bared[..bared.len().min(6)]);
        tested += usize::from(unguarded > 0);
    }
    assert!(tested > 0, "fixture: on no seed would the guard-free pass bare the outlet lake's bed or shore");
}

/// **Requirement 3, not over-broad.** On staged, ridge and planned worlds (crests, ledges
/// and scree at 1), every column 0.5 m or more above the lake's line and farther than 1 m
/// from any standing water is bared exactly where the guard-free pass bares it, and some are.
///
/// Catches: a guard kept too wide (a pool's reach or band far past 0.25 m, every basin kept
/// whether or not water stands in it, a lake line read rows too high).
#[test]
fn ground_away_from_water_is_bared_as_without_a_guard() {
    for (name, off) in [("staged", staged(2)), ("ridge", ridge(2)), ("planned", planned(3))] {
        let k = case(off, LOCAL);
        let wet = k.wet();
        // The lake's line: the outlet's row where the generator names one, else (a planned
        // map, whose secondary bowls start dry) the lowest standing water.
        let line_m = match k.outlet {
            Some(o) => f64::from(o.1) * k.c.voxel_m,
            None => wet.iter().map(|&i| k.water[i].unwrap()).fold(f64::INFINITY, f64::min),
        };
        assert!(line_m.is_finite(), "fixture: {name} has a lake");
        let away = k.away(line_m, 0.5, 1.0);
        let differ: Vec<(i64, i64, bool, bool)> = away
            .iter()
            .filter(|&&i| k.changed(&k.guarded, i) != k.changed(&k.unguarded, i))
            .map(|&i| (k.xz(i).0, k.xz(i).1, k.changed(&k.guarded, i), k.changed(&k.unguarded, i)))
            .collect();
        let bared = away.iter().filter(|&&i| k.changed(&k.guarded, i)).count();
        eprintln!("{name}: line {line_m} m, {} wet, {} columns away from water and hollows, {bared} bared, {} differ from the guard-free pass", wet.len(), away.len(), differ.len());
        assert!(bared > 0, "fixture: {name}: nothing away from water is bared");
        assert!(differ.is_empty(), "{name}: {} columns away from water picked differently from the guard-free pass (x, z, bared, bared without a guard), e.g. {:?}", differ.len(), &differ[..differ.len().min(6)]);
    }
}

/// **Requirement 3, dry bowls.** One hand-built torus the planned map's size (a plateau at
/// 16 rows with an 8 x 8 pit sunk to 6, draining to low ground at the back), with crests, ledges and scree at 1, under the
/// staged and the planned landform. The founding's own hydration ([`hydrate`] with the
/// landform's water) decides which pits hold water: the fixture asks that the staged one
/// does and the planned one does not (a planned map's secondary bowls start dry). The dry
/// planned pit (closed on every side by the plateau) and its lip are bared exactly as the
/// guard-free pass bares them, some of them at all; the staged pit's bed is kept.
///
/// Catches: a planned map's dry bowl guarded as if the founding filled it.
#[test]
fn a_planned_dry_bowl_is_bared_where_a_staged_pool_is_kept() {
    // The planned map's own size (its plan validates only on a map this big), 0.25 m voxels.
    let pit = |x: i64, z: i64| (60..68).contains(&x) && (60..68).contains(&z);
    let near = |x: i64, z: i64| (58..70).contains(&x) && (58..70).contains(&z);
    let landforms = [
        ("staged", Landform::Staged(cubarium_voxel::Recipe::DEFAULT)),
        ("planned", planned(3).landform),
    ];
    for (name, landform) in landforms {
        let c = Config { landform, exposed_rock: LOCAL, ..planned(3) };
        let (w, d) = (i64::from(c.width), i64::from(c.depth));
        let columns = move || (0..d).flat_map(move |z| (0..w).map(move |x| (x, z)));
        let mut ground = vec![Material::Air; c.cells()];
        for (x, z) in columns() {
            let t = if pit(x, z) { 6 } else if z >= 110 { 3 } else { 16 };
            ground[c.index(x, 0, z as u32)] = Material::Bedrock;
            for y in 1..=t {
                ground[c.index(x, y, z as u32)] = if y > t - 3 { Material::Soil } else { Material::Rock };
            }
        }
        let mut founded = World::from_terrain(c.clone(), ground.clone()).unwrap_or_else(|e| panic!("fixture: {name}: the pit world: {e:#}"));
        let water = c.landform.water().expect("fixture: the landform states its water").clone();
        hydrate(&mut founded, &water);
        let wet_pit = columns().filter(|&(x, z)| pit(x, z))
            .filter(|&(x, z)| founded.view().standing_depth_m(x, 6, z as u32) > STANDING_M)
            .count();
        let mut world = World::from_terrain(c.clone(), ground.clone()).unwrap();
        cubarium_voxel::exposed_rock::expose(&mut world);
        let mut unguarded = ground.clone();
        expose_in(&c, &LOCAL, &mut unguarded, None, &[]);
        let changed = |m: &[Material], x: i64, z: i64| (0..c.height).any(|y| m[c.index(x, y, z as u32)] != ground[c.index(x, y, z as u32)]);
        let cols: Vec<(i64, i64)> = columns().filter(|&(x, z)| near(x, z)).collect();
        let bared = cols.iter().filter(|&&(x, z)| changed(world.view().material, x, z)).count();
        let free = cols.iter().filter(|&&(x, z)| changed(&unguarded, x, z)).count();
        let differ = cols.iter().filter(|&&(x, z)| changed(world.view().material, x, z) != changed(&unguarded, x, z)).count();
        eprintln!("{name}: {wet_pit} of 64 pit columns hold standing water; near the pit {bared} bared, {free} with no guard, {differ} differ");
        assert!(free > 0, "fixture: {name}: the guard-free pass bares nothing near the pit");
        if name == "staged" {
            assert!(wet_pit > 0, "fixture: the staged founding pours nothing into the perched pit");
            let wet_bared = cols.iter().filter(|&&(x, z)| pit(x, z) && changed(world.view().material, x, z)).count();
            assert_eq!(wet_bared, 0, "staged: the filled pit's bed was bared");
        } else {
            assert_eq!(wet_pit, 0, "fixture: the planned founding filled its secondary bowl");
            assert_eq!(differ, 0, "planned: {differ} columns of a dry bowl and its lip picked differently from the guard-free pass ({bared} bared, {free} without a guard)");
        }
    }
}


