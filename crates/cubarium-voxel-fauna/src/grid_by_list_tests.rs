//! **GRID-BY-LIST: the grid on its by-list path across spread plant steps** ([`LiveGrid`]).
//! A spread step re-lays the layer's ground list when an entry arrives (the list then lives
//! at another address) and lists every site it moved or added; the grid reads the ground from
//! that list instead of comparing every entry. Whatever path it takes, its grid, ground keys
//! and pool index must equal a build from nothing, tick after tick, through slices, bites,
//! deposits on new faces (enough to make the list grow), pools coming and going. No tuned
//! number is asserted.

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig};

const V: f64 = 0.25;
const W: u32 = 28;
const H: u32 = 16;
const D: u32 = 12;
const SURFACE_Y: u32 = 2;
const STEP_EVERY: u32 = 8;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / f64::from(1u32 << 31)
    }
}

/// A moist plain, stands on about half its faces, stepped in slices.
fn scene(seed: u64, topology: Topology) -> (World, Flora) {
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, topology, seed, rain_m_per_s: 0.0, ..VoxelConfig::default() });
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.8 * cap });
            }
        }
    }
    let mut fc = FloraConfig::for_voxel_size(V).drop_seeds_checked_each_tick();
    (fc.step_every, fc.plant_slices, fc.plant_slice_tile) = (STEP_EVERY, 4, 4);
    for s in Species::ALL {
        fc.species_mut(s).propagule_rate = 3.0;
    }
    let mut flora = Flora::new(fc);
    let mut rng = Rng(seed);
    for z in 0..D {
        for x in 0..i64::from(W) {
            if rng.below(2) == 0 {
                continue;
            }
            let species = Species::ALL[rng.below(Species::ALL.len() as u64) as usize];
            let sc = flora.config().species(species).clone();
            let wood = sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min);
            flora.apply(&world, FloraCommand::Seed { x, z, species, wood });
        }
    }
    assert!(!flora.view().stands.is_empty(), "fixture: stands");
    (world, flora)
}

/// A consumer's bites and deposits; with `spread`, a deposit on every face of a few rows that
/// has no entry yet, which grows the layer's ground list past its room.
fn consume(rng: &mut Rng, flora: &mut Flora, spread: bool) {
    let sites: Vec<Site> = flora.view().stands.iter().map(|s| s.site).collect();
    for _ in 0..4 {
        if let Some(&s) = sites.get(rng.below(sites.len() as u64) as usize) {
            let lo = rng.below(6) as i64 + i64::from(SURFACE_Y);
            let _ = flora.take_foliage_in_layers(s, 1e-3 * rng.unit(), &(lo..=lo + 3));
            let _ = flora.take_litter(s, 1e-3 * rng.unit());
        }
    }
    let kinds = [DepositKind::Litter, DepositKind::Carrion, DepositKind::DeadWood];
    let rows = if spread { 3 } else { 0 };
    for _ in 0..rows {
        let z = rng.below(u64::from(D)) as u32;
        for x in 0..W {
            let site = Site { x, y: SURFACE_Y, z };
            if flora.view().ground_at(site).is_none() {
                // Now and then a heap deep enough to lay a pool.
                let organic = if rng.below(4) == 0 { 60.0 } else { 1e-3 * rng.unit() };
                let kind = kinds[rng.below(3) as usize];
                assert!(flora.deposit(site, Deposit { kind, organic, mineral: 0.01 * organic, energy: 2.0 * organic }));
            }
        }
    }
    // A pool on an old face that shrinks or goes.
    if let Some(&s) = sites.get(rng.below(sites.len() as u64) as usize) {
        let _ = flora.take_litter(s, 1e9 * rng.unit());
    }
}

fn env(grid: &LiveGrid) -> Vec<u8> {
    grid.cells.iter().map(|b| b & (ENV_MASK | POOL_BIT)).collect()
}

/// **The grid read from the change list across spread steps is a rebuild's**, including the
/// stages after a step that re-laid the ground list at another address; and those stages read
/// the ground from the list.
#[test]
fn a_moved_ground_list_after_a_spread_step_is_read_from_the_list_and_equals_a_rebuild() {
    let mut moved_by_list = 0;
    for (seed, topology) in [(5, Topology::Ring), (17, Topology::Torus)] {
        let (mut world, mut flora) = scene(seed, topology);
        let mut rng = Rng(seed ^ 0x9e37);
        let fauna = crate::Fauna::new(crate::FaunaConfig::default());
        let mut listed = LiveGrid::default();
        let mut at = 0usize;
        for tick in 0..96 {
            // Deposits on new faces just before a step, so the step closes an epoch over a
            // list that grew.
            consume(&mut rng, &mut flora, tick % 6 == 5);
            world.step();
            flora.step_clocked(&mut world, 1);
            let (view, fv) = (world.view(), flora.view());
            let moved = at != 0 && at != fv.ground.as_ptr() as usize;
            at = fv.ground.as_ptr() as usize;
            let patches = listed.patches;
            listed.refresh(&view, &fv, &fauna.view(), 1, (false, false));
            let mut fresh = LiveGrid::default();
            fresh.refresh(&view, &fv, &fauna.view(), 1, (false, false));
            let what = format!("seed {seed} {topology:?} tick {tick}");
            assert_eq!(env(&listed), env(&fresh), "{what}: the grid against a rebuild");
            assert_eq!(listed.ground, fresh.ground, "{what}: the ground keys");
            let (a, b) = (&listed.pools, &fresh.pools);
            assert_eq!((&a.col_start, &a.slot, &a.owner), (&b.col_start, &b.slot, &b.owner), "{what}: the pool index");
            assert!(a.runs.iter().map(|r| (r.0, r.1, r.2.to_bits())).eq(b.runs.iter().map(|r| (r.0, r.1, r.2.to_bits()))), "{what}: the pool runs");
            if moved && listed.patches > patches && listed.ground_by_list {
                moved_by_list += 1;
            }
        }
        assert!(listed.touched > 0, "seed {seed}: the listed path patched ({listed:?})");
    }
    assert!(moved_by_list > 0, "fixture: a ground list re-laid at another address by a step, then read from the list");
}

/// The ground read from a listed set of sites refuses a layer whose list is not the keys with
/// the listed arrivals merged in: an entry arrived unlisted before a listed one.
#[test]
fn an_unlisted_arrival_before_a_listed_site_is_refused() {
    let c = cubarium_voxel::fixture::config(6, 10, 4, Topology::Torus);
    let world = cubarium_voxel::World::empty(c.clone());
    let view = world.view();
    let (a, b, cc) = (Site { x: 1, y: 1, z: 1 }, Site { x: 2, y: 1, z: 0 }, Site { x: 3, y: 1, z: 2 });
    let ground = vec![Ground::new(a, 0.0), Ground::new(cc, 0.0)];
    let mut grid = LiveGrid::default();
    grid.ground = ground.iter().map(|g| (g.site, ground_organic(g))).collect();
    grid.pools = PoolIndex::build(&view, &ground, 40.0);
    let flora = cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::default());
    let more = vec![Ground::new(a, 0.0), Ground::new(b, 0.0), Ground::new(cc, 0.0)];
    let fv = FloraView { ground: &more, ..flora.view() };
    assert!(grid.ground_touched(&view, &fv, 40.0, &[cc]).is_none(), "b arrived unlisted before the listed c");
    // Listed, the same arrival is merged where it sorts and the index is a build's.
    assert!(grid.ground_touched(&view, &fv, 40.0, &[cc, b]).is_some(), "a listed arrival");
    let keys: Vec<(Site, u64)> = more.iter().map(|g| (g.site, ground_organic(g))).collect();
    assert_eq!(grid.ground, keys);
    let built = PoolIndex::build(&view, &more, 40.0);
    assert_eq!((&grid.pools.slot, &grid.pools.owner, &grid.pools.col_start), (&built.slot, &built.owner, &built.col_start));
}
