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
            assert!(super::same_pools(&listed, &fresh), "{what}: the pool runs");
            if moved && listed.patches > patches && listed.ground_by_list {
                moved_by_list += 1;
            }
        }
        assert!(listed.touched > 0, "seed {seed}: the listed path patched ({listed:?})");
    }
    assert!(moved_by_list > 0, "fixture: a ground list re-laid at another address by a step, then read from the list");
}


/// A tall plant, a fungus and an underplant that can replace the tall one.
fn layered_sites(sites: &[Site]) -> (World, Flora) {
    use cubarium_voxel::fixture;
    use cubarium_voxel_flora::SpeciesConfig;
    let mut world = fixture::flat(fixture::torus(16, 10, 16), sites[0].y);
    let v = world.config().voxel_m;
    let mut config = FloraConfig {
        step_every: 2, plant_slices: 2, plant_slice_tile: 0, groundcover_field: false,
        ..FloraConfig::for_voxel_size(v)
    };
    for (species, height, tolerance, radius) in [
        (Species::Springturf, 4.0, 0.25, 1.25),
        (Species::Velvetpad, 1.0, 1.25, 0.5),
        (Species::Glowcap, 2.0, 3.0, 0.5),
    ] {
        let sc = config.species_mut(species);
        sc.wood_max = 1.0;
        sc.alpha = 1.0;
        sc.maintenance = 0.0;
        sc.senescence = 0.0;
        sc.propagule_rate = 0.0;
        sc.cure_after_s = 0.0;
        sc.crown_height_m = [height * v; 2];
        sc.crown_radius_m = [radius * v; 2];
        sc.drown_depth_m = tolerance * v;
        sc.rootstock_after_s = 0.0;
        sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    }
    let mut flora = Flora::new(config);
    for &site in sites {
        world.apply(WorldCommand::SetMaterial { x: site.x.into(), y: site.y, z: site.z, material: Material::Soil });
        for species in [Species::Springturf, Species::Glowcap] {
            assert!(flora.apply(&world, FloraCommand::SeedOnFace { site, species, wood: 1.0 }));
        }
        assert!(flora.apply(&world, FloraCommand::SeedBeneath { site, species: Species::Velvetpad, wood: 1.0 }));
    }
    flora.step_clocked(&mut world, 1);
    (world, flora)
}

/// Drowning the top plant removes the first row. The survivor comes up past a
/// fungus whose footprint need not have moved, so its row must follow too.
#[test]
fn a_promotion_at_the_seam_repairs_every_layer_of_the_site() {
    let site = Site { x: 0, y: 1, z: 0 };
    let (mut world, mut flora) = layered_sites(&[site]);
    let v = world.config().voxel_m;
    let fauna = crate::Fauna::new(crate::FaunaConfig::default());
    let mut grid = LiveGrid::default();
    grid.refresh(&world.view(), &flora.view(), &fauna.view(), 1, (false, false));
    assert_eq!(grid.stands.len(), 3);
    let edge = world.config().index(-1, site.y + 4, 0);
    assert_ne!(grid.cells[edge] & ENV_MASK, 0);

    world.advance_tick();
    world.advance_tick();
    world.apply(WorldCommand::AddWater { x: 0, y: site.y + 1, z: 0, volume_m3: v * v * v });
    let _step = flora.begin_planned_clocked(&world, 1).unwrap();
    let fv = flora.view();
    assert_eq!(fv.stands.len(), 2);
    assert_eq!(fv.stands[0].species, Species::Velvetpad);
    assert_eq!(fv.stands[1].place, FaceLayer::Fungus);
    grid.refresh(&world.view(), &fv, &fauna.view(), 1, (false, false));
    assert_eq!(grid.cells[edge] & ENV_MASK, 0);
    let mut fresh = LiveGrid::default();
    fresh.refresh(&world.view(), &fv, &fauna.view(), 1, (false, false));
    super::patch_follow_grid_indep_tests::same_as_fresh("promoted", &grid, &fresh);
    assert_eq!((grid.rebuilds, grid.patches, grid.touched), (1, 1, 1));
}

/// At one site the newly promoted plant also drowns before the next look.
/// Its unchanged neighbour, the fungus, must keep its own footprint.
#[test]
fn two_deaths_before_one_look_leave_the_fungus_visible() {
    let corner = Site { x: 0, y: 1, z: 0 };
    let other = Site { x: 6, ..corner };
    let (mut world, mut flora) = layered_sites(&[corner, other]);
    let fauna = crate::Fauna::new(crate::FaunaConfig::default());
    let mut grid = LiveGrid::default();
    grid.refresh(&world.view(), &flora.view(), &fauna.view(), 1, (false, false));
    let volume_m3 = world.config().voxel_volume();
    for s in [corner, other] {
        world.apply(WorldCommand::AddWater { x: s.x.into(), y: s.y + 1, z: s.z, volume_m3 });
    }
    for _ in 0..2 {
        world.advance_tick();
        flora.step_clocked(&mut world, 1);
    }
    for s in [corner, other] {
        assert_eq!(flora.view().stand_at(s).unwrap().species, Species::Velvetpad);
    }
    world.apply(WorldCommand::AddWater { x: 0, y: corner.y + 2, z: 0, volume_m3 });
    world.advance_tick();
    flora.step_clocked(&mut world, 1);
    world.advance_tick();
    let _step = flora.begin_planned_clocked(&world, 1).unwrap();
    let (view, fv) = (world.view(), flora.view());
    assert_eq!(fv.stands.len(), 3);
    assert_eq!(fv.stands[0].species, Species::Glowcap);
    assert_eq!(fv.stands[1].species, Species::Velvetpad);
    grid.refresh(&view, &fv, &fauna.view(), 1, (false, false));
    let mut fresh = LiveGrid::default();
    fresh.rebuild(&view, &fv, 1);
    assert_eq!(super::sight_records(&grid), super::sight_records(&fresh));
    super::patch_follow_grid_indep_tests::same_as_fresh("two deaths", &grid, &fresh);
    assert_eq!((grid.rebuilds, grid.patches, grid.touched), (1, 1, 1));
}

#[test]
fn a_listed_replacement_is_atomic_and_refuses_changed_site_bounds() {
    let (world, flora) = scene(9, Topology::Ring);
    let fv = flora.view();
    let mut grid = LiveGrid::default();
    grid.rebuild(&world.view(), &fv, 1);
    let original = super::sight_records(&grid);
    let mut stands = fv.stands.to_vec();
    let (a, b) = (stands[0].species, stands.iter().find(|s| s.species != stands[0].species).unwrap().species);
    stands[0].species = b;
    stands[1].site = stands[0].site;
    let broken = FloraView { stands: (&stands).into(), ..fv };
    assert!(grid.diff_touched(&broken, &[0]).is_none(), "the face bounds changed");
    assert_eq!(super::sight_records(&grid), original);

    stands[1].site = fv.stands[1].site;
    let replacement = FloraView { stands: (&stands).into(), ..fv };
    assert!(grid.diff_touched(&replacement, &[0, stands.len() as u32]).is_none());
    assert_eq!(super::sight_records(&grid), original, "no partial commit on a later invalid index");
    assert!(grid.diff_touched(&replacement, &[0, 0]).is_some());
    assert_eq!(original[0].1, a);
    assert_eq!(grid.stands[0].species, b);
    let mut fresh = LiveGrid::default();
    fresh.rebuild(&world.view(), &replacement, 1);
    assert_eq!(super::sight_records(&grid), super::sight_records(&fresh));
}

/// Two equally tall plants share each face. At the corner the wide one loses
/// its leaves and shrinks below its neighbour. Farther along the seam it dies
/// instead. The eye misses both changes until after the plants have settled.
#[test]
fn a_swap_and_a_promotion_before_one_read_change_cover_across_both_seams() {
    use cubarium_voxel::fixture;
    use cubarium_voxel_flora::SpeciesConfig;
    let corner = Site { x: 0, y: 1, z: 0 };
    let flooded = Site { x: 6, ..corner };
    let mut world = fixture::flat(fixture::torus(16, 10, 16), corner.y);
    let v = world.config().voxel_m;
    let mut config = FloraConfig {
        step_every: 2, plant_slices: 2, plant_slice_tile: 0, groundcover_field: false,
        upkeep_q10: 1.0, ..FloraConfig::for_voxel_size(v)
    };
    for species in [Species::Springturf, Species::Velvetpad, Species::Glowcap] {
        let sc = config.species_mut(species);
        sc.wood_max = 1.0;
        sc.alpha = 1.0;
        sc.maintenance = 0.0;
        sc.senescence = 0.0;
        sc.propagule_rate = 0.0;
        sc.cure_after_s = 0.0;
        sc.graze_refuge = 0.0;
        sc.drown_depth_m = 2.0 * v;
        sc.crown_radius_m = [0.5 * v; 2];
        sc.crown_height_m = [4.0 * v; 2];
        sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    }
    // Even a small unpaid cost breaks the height tie once the sap is gone.
    let wide = config.species_mut(Species::Springturf);
    wide.crown_height_m = [2.0 * v, 4.0 * v];
    wide.crown_radius_m = [1.5 * v; 2];
    wide.drown_depth_m = 0.25 * v;
    wide.rootstock_after_s = 0.0;
    wide.reserve_cap = 1.0;
    wide.assimilation = 0.0;
    wide.maintenance = 0.01;
    wide.dieback = 1.0;
    let mut flora = Flora::new(config);
    for site in [corner, flooded] {
        world.apply(WorldCommand::SetMaterial { x: site.x.into(), y: site.y, z: site.z, material: Material::Soil });
        for species in [Species::Springturf, Species::Glowcap] {
            assert!(flora.apply(&world, FloraCommand::SeedOnFace { site, species, wood: 1.0 }));
        }
        assert!(flora.apply(&world, FloraCommand::SeedBeneath { site, species: Species::Velvetpad, wood: 1.0 }));
    }
    flora.step_clocked(&mut world, 1);
    let fauna = crate::Fauna::new(crate::FaunaConfig::default());
    let mut grid = LiveGrid::default();
    let z = world.config().depth - 1;
    let edges = [(-1, 0), (0, z), (-1, z)].map(|(x, z)| world.config().index(x, corner.y + 4, z));
    let far = world.config().index(flooded.x.into(), flooded.y + 4, z);
    let read = |grid: &mut LiveGrid, world: &World, flora: &Flora, what: &str, near, distant| {
        let (view, fv) = (world.view(), flora.view());
        grid.refresh(&view, &fv, &fauna.view(), 1, (false, false));
        let eye = grid.view(&view, Flavour::Flat);
        assert_eq!(edges.map(|i| eye.environment(i)), [near; 3], "{what}");
        assert_eq!(eye.environment(far), distant, "{what}");
        let mut fresh = LiveGrid::default();
        fresh.rebuild(&view, &fv, 1);
        super::patch_follow_grid_indep_tests::same_as_fresh(what, grid, &fresh);
    };
    let leaves = Some(Fine::FoliageCrown);
    for site in [corner, flooded] {
        assert_eq!(flora.view().stand_at(site).unwrap().species, Species::Springturf);
    }
    read(&mut grid, &world, &flora, "before", leaves, leaves);

    flora.take_sap(corner, 1.0).unwrap();
    flora.take_foliage(corner, 1.0).unwrap();
    world.apply(WorldCommand::AddWater { x: flooded.x.into(), y: flooded.y + 1, z: flooded.z, volume_m3: v * v * v });
    for _ in 0..2 {
        world.advance_tick();
        flora.step_clocked(&mut world, 1);
    }
    let fv = flora.view();
    for site in [corner, flooded] {
        assert_eq!(fv.stand_at(site).unwrap().species, Species::Velvetpad);
        assert!(fv.fungus_at(site).is_some());
    }
    assert_eq!(fv.stand_in(corner, FaceLayer::Under).unwrap().species, Species::Springturf);
    assert!(fv.stand_in(flooded, FaceLayer::Under).is_none());
    read(&mut grid, &world, &flora, "swapped and promoted", Some(Fine::StrippedCrown), None);
    assert_eq!((grid.rebuilds, grid.patches, grid.touched), (1, 1, 1));

    assert!(flora.apply(&world, FloraCommand::Clear { x: 0, z: 0 }));
    read(&mut grid, &world, &flora, "cleared", None, None);
    assert!(flora.apply(&world, FloraCommand::SeedOnFace { site: corner, species: Species::Springturf, wood: 1.0 }));
    read(&mut grid, &world, &flora, "replanted", leaves, None);
}
