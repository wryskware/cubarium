//! **PLANT-THREADS-TESTS: the worlds the independent same-result tests step**, built through
//! the layer's public API only, so the one ignored test below also builds on the commit
//! before PLANT-THREADS and gives the old serial loops' own saved bytes to compare with
//! (`plant_threads_indep_tests.rs` holds the tests proper).
//!
//! - [`big_world`]: every threaded piece past its real chunk floor when stepped whole: 128
//!   vines (64 a chunk of root boxes), over 1024 faces (512), every vine due to spread (8 a
//!   group), over 4096 ground entries (2048), and a root box of 5 x 5 columns a vine, so the
//!   drink wants pass 4096 (2048). Transpiration far above what the soil holds, so the
//!   vines' wants exceed the water and the settle's shares decide every credit.
//! - [`trench_world`]: two vines that plan the same sister site from the two walls of a
//!   trench; the second must find another (`spread_planned`'s fallback to `spread`).
//! - [`slices_world`]: a smaller busy wall for many slices, with spurs that flower, fruit and
//!   drop beads, and faces of two vines over one trench floor.

use cubarium_voxel::{CellEdit, Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};

use crate::{Command, Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Site, Species, VineSeed};

/// A world's saved bytes, the layer's saved bytes and its ledger (every float printed to the
/// bit by `Debug`) after one tick.
pub(crate) type Snap = (Vec<u8>, Vec<u8>, String);

pub(crate) fn snap(flora: &Flora, world: &World) -> Snap {
    (crate::snapshot::encode(flora), cubarium_voxel::snapshot::encode(world), format!("{:?}", flora.ledger))
}

/// Soil two voxels deep under every column (`y = 1, 2`), its pores filled to `pore` of
/// capacity, no rain; then `rock(x, y, z)` cells set to rock, `y >= 2`.
pub(crate) fn wet_ground(width: u32, height: u32, depth: u32, pore: f64, rock: impl Fn(u32, u32, u32) -> bool) -> World {
    let config = VoxelConfig { width, height, depth, voxel_m: 1.0, seed: 23, rain_m_per_s: 0.0, soil_hold_deg: 0.0, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let mut soil = Vec::new();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
                soil.push(CellEdit { x, y, z, material: Material::Soil });
            }
        }
    }
    world.apply_batch(&soil);
    let mut rocks = Vec::new();
    for z in 0..depth {
        for x in 0..width {
            for y in 2..height - 1 {
                if rock(x, y, z) {
                    rocks.push(CellEdit { x: i64::from(x), y, z, material: Material::Rock });
                }
            }
        }
    }
    world.apply_batch(&rocks);
    world
}

/// Leafiness a few orders of magnitude apart, so a sum taken in another order is another
/// number.
pub(crate) const LEAF: [f64; 8] = [1.0, 1e-6, 0.37, 3e-11, 0.9, 2e-4, 0.55, 7e-9];

/// Litter of `10^-4 .. 10^4` by site, for the same reason.
pub(crate) fn litter_of(x: u32, z: u32) -> f64 {
    10f64.powi(((x * 7 + z * 3) % 9) as i32 - 4) * (1.0 + 0.01 * f64::from(x))
}

pub(crate) fn lay_litter(flora: &mut Flora, world: &World) -> usize {
    let view = world.view();
    let c = view.config;
    let mut laid = 0;
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 1..c.height - 1 {
                if view.is_support(i64::from(x), y, z) {
                    let organic = litter_of(x, z + y);
                    let d = Deposit { kind: DepositKind::Litter, organic, mineral: 0.01 * organic, energy: 4.0 * organic };
                    laid += usize::from(flora.deposit(Site { x, y, z }, d));
                }
            }
        }
    }
    laid
}

/// Vines on both sides of a rock wall along x at `z = wall`, rows `3..=top`, one root at
/// every column on each side, each vine covering rows `3..3 + rows` of its column, the rows
/// taken in turn across all vines (so one vine's faces lie far apart in the slots), each
/// face its own leafiness ([`LEAF`]). Every `poor`-th vine starts with almost no reserve.
pub(crate) fn wall_vines(flora: &mut Flora, world: &World, wall: u32, rows: u32, every: u32, poor: usize) -> Vec<crate::VineId> {
    let width = world.config().width;
    let mut ids = Vec::new();
    for x in (0..width).step_by(every as usize) {
        for (dir, root_z) in [(FaceDir::PosZ, wall + 1), (FaceDir::NegZ, wall - 1)] {
            let reserve = if ids.len() % poor == poor - 1 { 0.01 } else { 3.0 };
            let seed = VineSeed { root: Site { x, y: 2, z: root_z }, first: Face::new(x, 3, wall, dir), reserve, lineage: None };
            ids.push((flora.seed_vine(world, seed).expect("a vine roots at the wall's foot"), x, dir));
        }
    }
    for row in 1..rows {
        for &(id, x, dir) in &ids {
            let leaf = LEAF[((row + x) % 8) as usize];
            assert!(flora.cover_face(world, id, Face::new(x, 3 + row, wall, dir), leaf), "fixture: face ({x}, {}, {wall}) covered", 3 + row);
        }
    }
    ids.into_iter().map(|v| v.0).collect()
}

/// See the module doc. `E = 4`, stepped whole.
pub(crate) fn big_world() -> (World, Flora) {
    let (w, d, wall) = (64u32, 68u32, 32u32);
    let world = wet_ground(w, 16, d, 0.6, |_, y, z| z == wall && (3..=13).contains(&y));
    let mut c = FloraConfig { step_every: 4, plant_slices: 1, plant_slice_tile: 0, ..FloraConfig::default() };
    {
        let v = &mut c.latticevine;
        v.rooting_radius = 2;
        v.transpiration_m3_per_s = 50.0;
        v.contest_check_s = cubarium_voxel::DT;
        v.spread_check_s = cubarium_voxel::DT;
        v.sister_min_dist = 1;
    }
    {
        let s = c.species_mut(Species::Glowcap);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    {
        let s = c.species_mut(Species::Springturf);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    let mut flora = Flora::new(c);
    let laid = lay_litter(&mut flora, &world);
    assert!(laid >= 2 * 2048, "fixture: {laid} ground entries laid, under two chunks of 2048");
    let ids = wall_vines(&mut flora, &world, wall, 9, 1, 8);
    assert!(ids.len() >= 2 * 64, "fixture: {} vines", ids.len());
    assert!(flora.cover.faces().len() >= 2 * 512 + 64, "fixture: {} faces", flora.cover.faces().len());
    let turf = flora.config().species(Species::Springturf).wood_max;
    let cap = flora.config().species(Species::Glowcap).wood_max;
    for x in (2..i64::from(w)).step_by(8) {
        flora.apply(&world, Command::Seed { x, z: 20, species: Species::Springturf, wood: turf });
        flora.apply(&world, Command::Seed { x: x + 3, z: 50, species: Species::Glowcap, wood: cap });
    }
    (world, flora)
}

/// The trench: rock walls along x at `z = 4` and `z = 6` (rows 3..=5, `x` 6..=18), the
/// trench floor `z = 5` soil but rock at `x = 11` and `x = 13`. Vine A roots at (10, 2, 5)
/// on the `z = 4` wall's face and covers x 10..=12; vine B roots at (14, 2, 5) on the other
/// wall's face and covers x 14 down to 9. Each vine's first free foot along its cover is
/// (12, 2, 5): both plan that sister. A takes its turn first and roots it; B must then root
/// at the next free foot along its own cover, (9, 2, 5) (x 11 rock, x 10 A's root).
pub(crate) fn trench_world(sisters: bool) -> (World, Flora) {
    let walls = |x: u32, y: u32, z: u32| (6..=18).contains(&x) && ((z == 4 || z == 6) && (3..=5).contains(&y) || z == 5 && y == 2 && (x == 11 || x == 13));
    let world = wet_ground(24, 8, 10, 0.6, walls);
    let mut c = FloraConfig { step_every: 4, plant_slices: 1, plant_slice_tile: 0, ..FloraConfig::default() };
    {
        let v = &mut c.latticevine;
        v.contest_check_s = 1e9;
        v.spread_check_s = cubarium_voxel::DT;
        v.sister_min_dist = 1;
        if !sisters {
            v.sister_cost = 1e9;
        }
        v.spur_share = 0.5;
        v.bud_s = 0.05;
        v.flower_s = 0.05;
        v.fruit_s = 0.05;
        v.spent_s = 0.05;
    }
    let mut flora = Flora::new(c);
    let a = flora
        .seed_vine(&world, VineSeed { root: Site { x: 10, y: 2, z: 5 }, first: Face::new(10, 3, 4, FaceDir::PosZ), reserve: 5.0, lineage: None })
        .expect("vine A roots");
    for x in 11..=12 {
        assert!(flora.cover_face(&world, a, Face::new(x, 3, 4, FaceDir::PosZ), 1.0));
    }
    let b = flora
        .seed_vine(&world, VineSeed { root: Site { x: 14, y: 2, z: 5 }, first: Face::new(14, 3, 6, FaceDir::NegZ), reserve: 5.0, lineage: None })
        .expect("vine B roots");
    for x in (9..=13).rev() {
        assert!(flora.cover_face(&world, b, Face::new(x, 3, 6, FaceDir::NegZ), 1.0));
    }
    let c = flora
        .seed_vine(&world, VineSeed { root: Site { x: 16, y: 2, z: 5 }, first: Face::new(16, 3, 4, FaceDir::PosZ), reserve: 5.0, lineage: None })
        .expect("vine C roots");
    for x in (14..=15).rev() {
        assert!(flora.cover_face(&world, c, Face::new(x, 3, 4, FaceDir::PosZ), 1.0));
    }
    assert!(a < b && b < c, "fixture: A, B and C take their turns in that order");
    (world, flora)
}

/// **One vine owning nearly every face**: on a wall along x at `z = 6` (rows 3..=5), vine M
/// roots at (2, 2, 7) and covers x 2..=21 on all three rows (60 faces); two poor vines with
/// two faces each, P on the same side at x 22..=23 and Q on the far side at x 10..=11.
/// `E = 8`.
pub(crate) fn dominant_world(slices: u32) -> (World, Flora) {
    let world = wet_ground(24, 8, 12, 0.6, |_, y, z| z == 6 && (3..=5).contains(&y));
    let mut c = FloraConfig { step_every: 8, plant_slices: slices, plant_slice_tile: 0, ..FloraConfig::default() };
    {
        let v = &mut c.latticevine;
        v.contest_check_s = cubarium_voxel::DT;
        v.spread_check_s = cubarium_voxel::DT;
        v.wood_upkeep = 2e-2;
        v.leaf_upkeep = 1e-2;
    }
    let mut flora = Flora::new(c);
    let m = flora
        .seed_vine(&world, VineSeed { root: Site { x: 2, y: 2, z: 7 }, first: Face::new(2, 3, 6, FaceDir::PosZ), reserve: 8.0, lineage: None })
        .expect("vine M roots");
    for y in 3..=5 {
        for x in 2..=21 {
            if (x, y) != (2, 3) {
                assert!(flora.cover_face(&world, m, Face::new(x, y, 6, FaceDir::PosZ), LEAF[((x + y) % 8) as usize]));
            }
        }
    }
    let p = flora
        .seed_vine(&world, VineSeed { root: Site { x: 23, y: 2, z: 7 }, first: Face::new(23, 3, 6, FaceDir::PosZ), reserve: 0.0, lineage: None })
        .expect("vine P roots");
    assert!(flora.cover_face(&world, p, Face::new(22, 3, 6, FaceDir::PosZ), 0.5));
    let q = flora
        .seed_vine(&world, VineSeed { root: Site { x: 10, y: 2, z: 5 }, first: Face::new(10, 3, 6, FaceDir::NegZ), reserve: 0.0, lineage: None })
        .expect("vine Q roots");
    assert!(flora.cover_face(&world, q, Face::new(11, 3, 6, FaceDir::NegZ), 0.5));
    (world, flora)
}

/// A smaller busy wall for stepping in many slices (`E = 40`): vines on both sides of a
/// wall along x at `z = 8` round the ring, every other column, three rows each, rich and
/// poor; spurs on a half-second cycle; litter on every support; turf and glowcaps.
pub(crate) fn slices_world(slices: u32) -> (World, Flora) {
    let (w, d, wall) = (32u32, 16u32, 8u32);
    let world = wet_ground(w, 10, d, 0.6, |_, y, z| z == wall && (3..=7).contains(&y));
    let mut c = FloraConfig { step_every: 40, plant_slices: slices, plant_slice_tile: 0, ..FloraConfig::default() };
    {
        let v = &mut c.latticevine;
        v.transpiration_m3_per_s = 2.0;
        v.contest_check_s = cubarium_voxel::DT;
        v.spread_check_s = cubarium_voxel::DT;
        v.sister_min_dist = 1;
        v.spur_share = 0.5;
        v.bud_s = 0.5;
        v.flower_s = 0.5;
        v.fruit_s = 0.5;
        v.spent_s = 0.5;
        v.wood_upkeep = 2e-2;
        v.leaf_upkeep = 1e-2;
    }
    {
        let s = c.species_mut(Species::Springturf);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    {
        let s = c.species_mut(Species::Glowcap);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    let mut flora = Flora::new(c);
    lay_litter(&mut flora, &world);
    wall_vines(&mut flora, &world, wall, 3, 2, 3);
    let turf = flora.config().species(Species::Springturf).wood_max;
    let cap = flora.config().species(Species::Glowcap).wood_max;
    for x in (1..i64::from(w)).step_by(4) {
        flora.apply(&world, Command::Seed { x, z: 3, species: Species::Springturf, wood: turf });
        flora.apply(&world, Command::Seed { x: x + 1, z: 12, species: Species::Glowcap, wood: cap });
    }
    (world, flora)
}

/// One world tick and the layer's clocked tick on `threads`: the chained schedule, or the
/// overlapped one's parts with the drink settled after the world's step.
pub(crate) fn tick(flora: &mut Flora, world: &mut World, planned: bool, threads: usize) {
    if planned {
        if let Some(mut step) = flora.begin_planned_clocked(world, threads) {
            flora.read_planned(&mut step, world, threads);
            flora.plan_drink(&mut step, world, threads);
            flora.finish_planned(step, world, threads);
        }
        world.step();
        flora.settle_drink(world);
    } else {
        world.step();
        flora.step_clocked(world, threads);
    }
}

/// **The old/new check** (not a same-result test: run by name). Steps the worlds above at
/// 8 threads and writes one line a tick, the hash of its [`Snap`], to the file named by
/// `CUBARIUM_PT_DUMP`. Built on the commit before PLANT-THREADS (this file and its `mod`
/// line only) it gives the old serial loops' lines; on this one, the threaded slice's.
#[test]
#[ignore = "old/new check: run by name with CUBARIUM_PT_DUMP=<file>"]
fn dump_saved_bytes_for_the_old_new_check() {
    use std::hash::{Hash, Hasher};
    let Ok(path) = std::env::var("CUBARIUM_PT_DUMP") else {
        panic!("CUBARIUM_PT_DUMP names no file");
    };
    let mut out = String::new();
    let mut line = |name: &str, t: u32, s: &Snap| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        s.hash(&mut h);
        out.push_str(&format!("{name} {t} {:016x} {} {}\n", h.finish(), s.0.len(), s.1.len()));
    };
    for planned in [false, true] {
        let (mut world, mut flora) = big_world();
        for t in 1..=12 {
            tick(&mut flora, &mut world, planned, 8);
            line(&format!("big planned={planned}"), t, &snap(&flora, &world));
        }
        let (mut world, mut flora) = trench_world(true);
        for t in 1..=40 {
            tick(&mut flora, &mut world, planned, 8);
            line(&format!("trench planned={planned}"), t, &snap(&flora, &world));
        }
        for slices in [1, 4] {
            let (mut world, mut flora) = dominant_world(slices);
            for t in 1..=32 {
                tick(&mut flora, &mut world, planned, 8);
                line(&format!("dominant slices={slices} planned={planned}"), t, &snap(&flora, &world));
                if t == 11 {
                    world.apply(WorldCommand::SetMaterial { x: 10, y: 2, z: 5, material: Material::Air });
                }
            }
        }
        for slices in [40, 4] {
            let (mut world, mut flora) = slices_world(slices);
            for t in 1..=160 {
                tick(&mut flora, &mut world, planned, 8);
                line(&format!("slices={slices} planned={planned}"), t, &snap(&flora, &world));
            }
        }
    }
    std::fs::write(&path, out).expect("the dump is written");
}
