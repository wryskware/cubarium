//! COLONY-REACH-GATES (the implementer's focused checks): a new colony's ground is one walking
//! component; a butcher or fell job is not taken with no store on its site's component, and a
//! running butcher whose store goes out of reach sets its cut down once and stops.
//!
//! Tiny flat dry worlds, the day clock off; reach is cut by full-depth rock walls (two of them,
//! since x wraps round the ring).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{jobs, place_store, state, Blocked, JobKind, Phase, Status};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Founder, Placed};
use cubarium_voxel_flora::{Flora, FloraConfig, PlantPlaced, PlantStage, Site, Species};
use cubarium_voxel_sim::colony_start;
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;
const V: f64 = 0.25;
const W: u32 = 32;
const D: u32 = 12;

fn flat_world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 12,
        depth: D,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=SUPPORT_Y {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn sim_with(world: World, config: FaunaConfig) -> Sim {
    Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

/// Full-depth rock walls three voxels tall at each `x`.
fn walls(world: &mut World, xs: &[i64]) {
    for &x in xs {
        for z in 0..D {
            for y in SUPPORT_Y + 1..=SUPPORT_Y + 4 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(SUPPORT_Y + 1) * V, (f64::from(z) + 0.5) * V]
}

fn no_store_count(sim: &Sim, d: u64) -> u32 {
    let ix = Blocked::ALL.iter().position(|b| *b == Blocked::NoReachableStore).unwrap();
    state(sim.fauna()).designations.get(d).map_or(0, |d| d.reasons[ix])
}

/// The walls at x 12 and 24 split the ring in two: x 25..=11 (the colonist's side) and 13..=23.
/// A fell with its only store across the wall is never taken (the stand stands, the designation
/// stays open and counts no_reachable_store); a store on the colonist's side lets it be felled.
#[test]
fn a_fell_with_no_store_on_its_ground_stays_open_until_one_is() {
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.fell_s = 0.2;
    let mut world = flat_world();
    walls(&mut world, &[12, 24]);
    let mut sim = sim_with(world, config);
    let site = Site { x: 9, y: SUPPORT_Y, z: 6 };
    let stand = match sim.edit(|e| e.place_plant(Species::Bloomcrown, At::Face { x: site.x, y: site.y, z: site.z }, PlantStage::Mature)) {
        Ok(PlantPlaced::Stand { id }) => id,
        other => panic!("a stand: {other:?}"),
    };
    let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
    place_store(sim.fauna_mut(), ground(18, 6), V, 1e6).expect("a store across the wall");
    let d = jobs::fell::designate(sim.fauna_mut(), stand, site).expect("a fell designation");
    for t in 0..200 {
        sim.step();
        let (_, job, _, _) = cubarium_voxel_colony::colonist(sim.fauna(), colonist).expect("the colonist");
        assert_ne!(job.kind, JobKind::Fell, "tick {t}: the fell was taken with no store on its ground");
    }
    assert!(sim.flora().view().stand_at(site).is_some_and(|s| s.id == stand), "the stand still stands");
    assert_eq!(state(sim.fauna()).designations.get(d).map(|d| d.status), Some(Status::Open), "the designation stays open");
    assert!(no_store_count(&sim, d) > 0, "and counts no_reachable_store");
    place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).expect("a store on the colonist's side");
    let felled = (0..600).any(|_| {
        sim.step();
        sim.flora().view().stand_at(site).is_none()
    });
    assert!(felled, "with a store on its ground the stand is felled");
}

/// A butcher running when its only store goes out of reach (walls rise between the carcass and
/// the store while it cuts) sets that cut down loose at once and stops: no second cut, one loose load,
/// the designation open and counted no_reachable_store, the pool not spent.
#[test]
fn a_butcher_whose_store_goes_out_of_reach_sets_its_cut_down_once_and_stops() {
    let mut flora = FloraConfig::default();
    flora.carrion_decomposition = 0.0;
    let config = FaunaConfig::default();
    let mut sim = Sim::new(flat_world(), Flora::new(flora), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    let grazer = match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x: 9, y: SUPPORT_Y, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("a grazer: {other:?}"),
    };
    sim.edit(|e| cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, grazer, 1.0, Founder::Colonist));
    // REMAINS: the dead body's record holds its matter, by the dead animal's id.
    let pool = |sim: &Sim| sim.fauna().view().remains.iter().find(|r| r.id == grazer).map_or(0.0, |r| r.held.organic);
    let pool0 = pool(&sim);
    assert!(pool0 > 0.0, "the dead body holds its matter");
    let load = pool0 / 6.0;
    let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
    set_meat_load(&mut sim, colonist, load);
    // FOOD-STAPLE-3: work is paced per unit of the cut; one second for this one.
    sim.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 1.0 / load;
    place_store(sim.fauna_mut(), ground(18, 6), V, 1e6).expect("a store, reachable for now");
    let d = jobs::butcher::designate(sim.fauna_mut(), grazer).expect("a butcher designation");
    let working = (0..600).any(|_| {
        sim.step();
        cubarium_voxel_colony::colonist(sim.fauna(), colonist).is_some_and(|(_, j, _, _)| j.kind == JobKind::Butcher && j.phase == Phase::Work)
    });
    assert!(working, "the colonist took the butcher job and reached the carcass");
    walls(sim.world_mut(), &[12, 24]);
    let mut cuts = 0;
    let mut held = false;
    let (mut cut_at, mut down_at) = (None, None);
    for t in 0..800u64 {
        sim.step();
        let has = cubarium_voxel_colony::colonist(sim.fauna(), colonist).is_some_and(|(_, _, c, _)| c.load.is_some());
        if has && !held {
            cuts += 1;
            cut_at.get_or_insert(t);
        }
        if held && !has {
            down_at.get_or_insert(t);
        }
        held = has;
    }
    // Set down where it stands, not after walking into the wall until the job's block times out.
    let block_ticks = (sim.fauna().config().settlement.blocked_after_s * f64::from(cubarium_voxel_fauna::TICK_HZ)) as u64;
    let (cut_at, down_at) = (cut_at.expect("a cut"), down_at.expect("set down"));
    assert!(down_at - cut_at < block_ticks, "the cut is set down at once ({} ticks), not after the block ({block_ticks})", down_at - cut_at);
    let taken = cubarium_voxel_colony::ledger(sim.fauna()).from_fauna.organic;
    let s = state(sim.fauna());
    eprintln!("butcher: pool {pool0}, load {load}, taken {taken}, cuts {cuts}, loose {}", s.items.0.len());
    assert_eq!(cuts, 1, "one cut, then it stops");
    assert!(taken > 0.0 && taken <= load + 1e-12, "one load taken ({taken} of {load})");
    assert_eq!(s.items.0.len(), 1, "the cut lies loose where it was set down");
    assert!(!held, "its hands are empty");
    assert_eq!(s.designations.get(d).map(|d| d.status), Some(Status::Open), "the designation stays open");
    assert!(no_store_count(&sim, d) > 0, "and counts no_reachable_store");
    assert!(pool(&sim) > pool0 - load - 1e-9, "the pool is not spent");
}

/// The walls at x 0 and 10 leave a small ground (x 2..=8) and a large one (x 12..=30). The
/// colony takes the largest component among the start site's faces that fits it, and the
/// world's largest when none near does.
#[test]
fn the_colony_ground_is_the_largest_near_component_that_fits_else_the_largest() {
    let mut world = flat_world();
    walls(&mut world, &[0, 10]);
    let sim = sim_with(world, FaunaConfig::default());
    let walk = sim.colonist_walk();
    let ring = f64::from(W) * V;
    let faces = |xs: std::ops::RangeInclusive<u32>| -> Vec<Site> {
        xs.flat_map(|x| (0..D).map(move |z| Site { x, y: SUPPORT_Y, z })).filter(|&s| walk.component_of(s).is_some()).collect()
    };
    // The columns hugging a wall stand on strips of their own; the grounds are the cores.
    let (small, large) = (faces(2..=8), faces(12..=30));
    assert!(!small.is_empty() && !large.is_empty(), "both grounds have nodes");
    let ks = walk.component_of(small[0]).unwrap();
    let kl = walk.component_of(large[0]).unwrap();
    assert!(small.iter().all(|&s| walk.component_of(s) == Some(ks)) && large.iter().all(|&s| walk.component_of(s) == Some(kl)) && ks != kl);
    // Near the small ground only, a colony it fits: the small ground.
    let g = colony_start::choose(&walk, &small, 2, 0.5, ring).unwrap();
    assert_eq!((g.component, g.near), (ks, true));
    // Near both: the larger.
    let mut both = small.clone();
    both.extend(&large);
    let g = colony_start::choose(&walk, &both, 2, 0.5, ring).unwrap();
    assert_eq!((g.component, g.near), (kl, true));
    // Near the small ground only, a colony it can't fit at this spacing: the world's largest.
    let fit = colony_start::spaced(&walk, small.iter().copied(), usize::MAX, 0.5, ring).len();
    let g = colony_start::choose(&walk, &small, fit + 1, 0.5, ring).unwrap();
    assert_eq!((g.component, g.near), (kl, false));
    assert!(g.holds(&walk, large[0]) && !g.holds(&walk, small[0]));
}

/// REACH-GATES-2: a hunt is taken only with a store for one meat load on the hunter's own
/// walking component (the kill site isn't known at assignment). With its only store across the
/// wall the hunt stays open, counted no_reachable_store, and the grazer is never struck; a store
/// on the hunter's side lets the hunt be taken.
#[test]
fn a_hunt_with_no_store_on_the_hunters_ground_stays_open_until_one_is() {
    let mut world = flat_world();
    walls(&mut world, &[12, 24]);
    let mut sim = sim_with(world, FaunaConfig::default());
    // Keep the quarry within the hunter's physical ability in this fixture.
    sim.fauna_mut().config_mut().settlement.wood_meat.strike.power = 0.5;
    let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    let grazer = match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x: 9, y: SUPPORT_Y, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("a grazer: {other:?}"),
    };
    place_store(sim.fauna_mut(), ground(18, 6), V, 1e6).expect("a store across the wall");
    let d = jobs::hunt::designate(sim.fauna_mut(), grazer).expect("a hunt designation");
    for t in 0..100 {
        sim.step();
        let (_, job, _, _) = cubarium_voxel_colony::colonist(sim.fauna(), colonist).expect("the colonist");
        assert_ne!(job.kind, JobKind::Hunt, "tick {t}: the hunt was taken with no store on the hunter's ground");
    }
    assert_eq!(state(sim.fauna()).designations.get(d).map(|d| d.status), Some(Status::Open), "the hunt stays open");
    assert!(no_store_count(&sim, d) > 0, "and counts no_reachable_store");
    place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).expect("a store on the hunter's side");
    let taken = (0..100).any(|_| {
        sim.step();
        cubarium_voxel_colony::colonist(sim.fauna(), colonist).is_some_and(|(_, job, _, _)| job.kind == JobKind::Hunt)
            || state(sim.fauna()).designations.get(d).is_none_or(|d| d.status != Status::Open)
    });
    assert!(taken, "with a store on its ground the hunt is taken");
}

/// Sets the colony's carried load (`carry_load`, a share of the carrier's body) so that
/// `colonist`'s load is `load` organic units (FOOD-STAPLE-2: a butcher's cut is that load).
fn set_meat_load(sim: &mut Sim, colonist: u64, load: f64) {
    let body = sim.fauna().view().animals.iter().find(|a| a.id == colonist).expect("the colonist").body;
    sim.fauna_mut().config_mut().settlement.gather.carry_body_fraction = load / body;
}
