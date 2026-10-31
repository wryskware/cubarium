//! **FAUNA-MAPS M2: the grid on the plant clock** ([`LiveGrid`] reading the plant layer's
//! change list). Between plant steps a patch re-reads only the listed stands and ground
//! entries; its grid must equal, byte for byte, the one a whole comparison and a rebuild from
//! nothing give, through bites of every kind, deposits on old and new faces (some deep enough to
//! lay a pool) and plant steps, on a ring and on a torus. No tuned number is asserted.

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig};

const V: f64 = 0.25;
const W: u32 = 32;
const H: u32 = 24;
const D: u32 = 12;
const SURFACE_Y: u32 = 3;
const STEP_EVERY: u32 = 5;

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

/// A plain of stands (plants of three species and glowcaps, some at the seams), grown a few
/// plant steps on a clock of `STEP_EVERY` ticks.
fn scene(seed: u64, topology: Topology) -> (World, Flora, Vec<Site>) {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, topology, seed, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut flora = Flora::new(FloraConfig { step_every: STEP_EVERY, ..FloraConfig::default() });
    let mut sites = Vec::new();
    for k in 0..24u32 {
        // Some on the x seam and the z rows at the ends.
        let x = if k % 6 == 0 { [0, W - 1][k as usize % 2] } else { rng.below(u64::from(W)) as u32 };
        let z = if k % 7 == 0 { [0, D - 1][k as usize % 2] } else { rng.below(u64::from(D)) as u32 };
        let species = [Species::Springturf, Species::Bloomcrown, Species::Lanternberry, Species::Glowcap][k as usize % 4];
        let wood = flora.config().species(species).wood_max * (0.3 + 0.7 * rng.unit());
        if flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood }) {
            sites.push(Site { x, y: SURFACE_Y, z });
        }
    }
    for _ in 0..3 * STEP_EVERY {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    assert!(!flora.view().stands.is_empty(), "fixture: stands");
    (world, flora, sites)
}

/// What consumers do between plant steps: bites of every layer band, grazed caps, mycelium,
/// fruit and nectar taken, litter taken, and deposits on old and new faces.
fn consume(rng: &mut Rng, flora: &mut Flora, sites: &[Site]) {
    for _ in 0..4 {
        let s = sites[rng.below(sites.len() as u64) as usize];
        let lo = rng.below(6) as i64 + i64::from(SURFACE_Y);
        let want = if rng.below(3) == 0 { 1e9 } else { 1e-3 * rng.unit() };
        let _ = flora.take_foliage_in_layers(s, want, &(lo..=lo + rng.below(4) as i64));
        let _ = flora.take_foliage_of(s, FaceLayer::Fungus, 1e-3 * rng.unit(), &(i64::MIN..=i64::MAX));
    }
    let s = sites[rng.below(sites.len() as u64) as usize];
    let _ = flora.take_mycelium(s, 1e-3 * rng.unit());
    let _ = flora.take_stand_fruit(s, 1e9);
    let _ = flora.take_stand_nectar(s, 1e9);
    let _ = flora.take_litter(s, 1e-3 * rng.unit());
    // A deposit on any face, some new; now and then a heap deep enough to lay a pool.
    let site = Site { x: rng.below(u64::from(W)) as u32, y: SURFACE_Y, z: rng.below(u64::from(D)) as u32 };
    let organic = if rng.below(8) == 0 { 60.0 } else { 1e-3 * rng.unit() };
    let kind = [DepositKind::Litter, DepositKind::Carrion, DepositKind::DeadWood][rng.below(3) as usize];
    assert!(flora.deposit(site, Deposit { kind, organic, mineral: 0.01 * organic, energy: 2.0 * organic }));
}

fn env(grid: &LiveGrid) -> Vec<u8> {
    grid.cells.iter().map(|b| b & (ENV_MASK | POOL_BIT)).collect()
}

/// **The listed patch's grid is the whole comparison's and a rebuild's**, tick after tick, and
/// the listed path is what patches between plant steps.
#[test]
fn the_listed_patch_equals_a_whole_comparison_and_a_rebuild() {
    for (seed, topology) in [(3, Topology::Ring), (11, Topology::Torus), (29, Topology::Torus)] {
        let (mut world, mut flora, sites) = scene(seed, topology);
        let mut rng = Rng(seed ^ 0x5bd1);
        let clocked = crate::Fauna::new(crate::FaunaConfig::default());
        let mut whole_cfg = crate::FaunaConfig::default();
        whole_cfg.maps.plant_clock = false;
        let whole = crate::Fauna::new(whole_cfg);
        let mut listed = LiveGrid::default();
        let mut compared = LiveGrid::default();
        for tick in 0..60 {
            consume(&mut rng, &mut flora, &sites);
            // Two stages a tick, a withdrawal between them.
            for stage in 0..2 {
                if stage == 1 {
                    consume(&mut rng, &mut flora, &sites);
                }
                let (view, fv) = (world.view(), flora.view());
                listed.refresh(&view, &fv, &clocked.view(), 1, (false, false));
                compared.refresh(&view, &fv, &whole.view(), 1, (false, false));
                let mut fresh = LiveGrid::default();
                fresh.refresh(&view, &fv, &clocked.view(), 1, (false, false));
                let what = format!("seed {seed} {topology:?} tick {tick} stage {stage}");
                assert_eq!(env(&listed), env(&fresh), "{what}: listed against a rebuild");
                assert_eq!(env(&compared), env(&fresh), "{what}: whole against a rebuild");
                assert_eq!(listed.ground, fresh.ground, "{what}: the ground keys");
                assert_eq!(listed.pools.slot, fresh.pools.slot, "{what}: the pool slots");
            }
            world.step();
            flora.step_clocked(&mut world, 1);
        }
        assert!(listed.touched > 0, "seed {seed}: the listed path patched ({listed:?})");
        assert_eq!(compared.touched, 0, "seed {seed}: the switch off compares whole");
    }
}

/// A view built by hand over other stands is read whole, whatever the layer's list says.
#[test]
fn a_hand_built_view_is_read_whole() {
    let (world, flora, _) = scene(7, Topology::Ring);
    let fauna = crate::Fauna::new(crate::FaunaConfig::default());
    let view = world.view();
    let mut grid = LiveGrid::default();
    grid.refresh(&view, &flora.view(), &fauna.view(), 1, (false, false));
    let mut stands = flora.view().stands.to_vec();
    let i = stands.iter().position(|s| s.foliage > 0.0).expect("fixture: a leafy stand");
    for k in 0..stands[i].layer_stock.len() {
        stands[i].layer_stock[k] = 0.0;
    }
    stands[i].foliage = 0.0;
    let fv = FloraView { stands: &stands, ..flora.view() };
    assert!(fv.touched_since(flora.view().touch_cursor()).is_none(), "the list does not describe it");
    grid.refresh(&view, &fv, &fauna.view(), 1, (false, false));
    let mut fresh = LiveGrid::default();
    fresh.refresh(&view, &fv, &fauna.view(), 1, (false, false));
    assert_eq!(env(&grid), env(&fresh));
}
