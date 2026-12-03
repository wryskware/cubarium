//! REACH-GATES-TESTS (independent of the implementer's checks): a new colony's ground is one
//! walking component chosen by the rule "the largest among the start site's components that fits
//! the whole colony at its spacing, else the world's largest"; butcher, fell and hunt jobs are
//! taken only with a store that has room for one load on the job's walking component; the
//! no_reachable_store count belongs to the blocked designation alone; a cut set down for want of
//! a reachable store keeps its material exact and the job is not taken again.
//!
//! Tiny flat dry worlds with the day clock off. Reach is cut by full-depth rock walls one metre
//! tall (x wraps round the ring, so a split needs two walls). Expectations come from the stated
//! rules and hand-worked geometry (V = 0.25 m voxels), not from the code's current output.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{jobs, place_store, state, Blocked, JobKind, Phase, Status};
use cubarium_voxel_fauna::{BodySpec, ComponentId, Fauna, FaunaConfig, Founder, Placed, RouteGraph};
use cubarium_voxel_flora::{Flora, FloraConfig, PlantPlaced, PlantStage, Site, Species};
use cubarium_voxel_sim::colony_start::{choose, spaced};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;
const V: f64 = 0.25;
const W: u32 = 32;
const D: u32 = 12;
const RING: f64 = W as f64 * V;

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

/// Rock from just above the ground up `tall` voxels over columns `xs` × rows `zs`.
fn rock(world: &mut World, xs: std::ops::RangeInclusive<u32>, zs: std::ops::RangeInclusive<u32>, tall: u32) {
    for x in xs {
        for z in zs.clone() {
            for y in SUPPORT_Y + 1..=SUPPORT_Y + tall {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
}

/// Full-depth walls four voxels tall at each `x`.
fn walls(world: &mut World, xs: &[u32]) {
    for &x in xs {
        rock(world, x..=x, 0..=D - 1, 4);
    }
}

fn sim_with(world: World, flora: FloraConfig, config: FaunaConfig) -> Sim {
    Sim::new(world, Flora::new(flora), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn face(x: u32, z: u32) -> Site {
    Site { x, y: SUPPORT_Y, z }
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(SUPPORT_Y + 1) * V, (f64::from(z) + 0.5) * V]
}

fn comp(walk: &RouteGraph, s: Site) -> ComponentId {
    walk.component_of(s).unwrap_or_else(|| panic!("{s:?} is a walking node"))
}

fn no_store_count(sim: &Sim, d: u64) -> u32 {
    let ix = Blocked::ALL.iter().position(|b| *b == Blocked::NoReachableStore).unwrap();
    state(sim.fauna()).designations.get(d).map_or(0, |d| d.reasons[ix])
}

fn status(sim: &Sim, d: u64) -> Option<Status> {
    state(sim.fauna()).designations.get(d).map(|d| d.status)
}

fn job_kind(sim: &Sim, colonist: u64) -> JobKind {
    cubarium_voxel_colony::colonist(sim.fauna(), colonist).expect("the colonist").1.kind
}

/// One load of the fell's wood in the store-room measure (FOOD-STAPLE: a store's organic room is
/// organic units, as the stump's loose wood lots are), from this config's own knobs.
fn wood_load(config: &FaunaConfig) -> f64 {
    config.settlement.wood_meat.wood_load
}

/// One meat load in the store-room measure: the colonist's carried load (FOOD-STAPLE-2, a share
/// of its body), organic units.
fn meat_load(sim: &Sim, colonist: u64) -> f64 {
    let body = sim.fauna().view().animals.iter().find(|a| a.id == colonist).expect("the colonist").body;
    sim.fauna().config().settlement.carry_load(body)
}

/// Sets the colony's carried load (`carry_load`, a share of the carrier's body) so that
/// `colonist`'s load is `load` organic units (FOOD-STAPLE-2: a butcher's cut is that load).
fn set_meat_load(sim: &mut Sim, colonist: u64, load: f64) {
    let body = sim.fauna().view().animals.iter().find(|a| a.id == colonist).expect("the colonist").body;
    sim.fauna_mut().config_mut().settlement.gather.carry_body_fraction = load / body;
}

fn stand(sim: &mut Sim, site: Site) -> u64 {
    match sim.edit(|e| e.place_plant(Species::Bloomcrown, At::Face { x: site.x, y: site.y, z: site.z }, PlantStage::Mature)) {
        Ok(PlantPlaced::Stand { id }) => id,
        other => panic!("a stand: {other:?}"),
    }
}

/// A browser killed at `(x, z)`: its dead body's id (REMAINS: its record, by the dead animal's
/// id, holds its matter).
fn carcass(sim: &mut Sim, x: u32, z: u32) -> u64 {
    let grazer = match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x, y: SUPPORT_Y, z }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("a grazer: {other:?}"),
    };
    sim.edit(|e| cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, grazer, 1.0, Founder::Colonist));
    assert!(sim.fauna().view().remains.iter().any(|r| r.id == grazer && r.held.organic > 0.0), "the dead body holds its matter");
    grazer
}

// ---------------------------------------------------------------------------------------------
// The colony's start ground.
// ---------------------------------------------------------------------------------------------

/// Walls at x 0, 5 and 13 make three grounds: A (x 2..=3, 24 nodes), B (x 7..=11, 60 nodes) and
/// C (x 15..=30, the world's largest); the columns hugging a wall are strips of their own.
/// Near the site: two adjacent faces of B (0.25 m apart) and three faces of A 1 m apart. A colony
/// of three at 0.9 m fits on A's near faces but not on B's, so A is chosen though B and C are
/// larger. Rejects: counting another component's near faces towards B (B would "fit" on
/// b1 + A's faces), taking the largest near component regardless of fit, or skipping to C.
#[test]
fn the_ground_is_the_largest_near_component_that_fits_on_its_own_near_faces() {
    let mut world = flat_world();
    walls(&mut world, &[0, 5, 13]);
    let sim = sim_with(world, FloraConfig::default(), FaunaConfig::default());
    let walk = sim.colonist_walk();
    let (a, b, c) = (comp(&walk, face(2, 6)), comp(&walk, face(9, 6)), comp(&walk, face(20, 6)));
    let sizes = walk.sizes();
    assert!(a != b && b != c && a != c, "three separate grounds");
    assert!(sizes[&a] < sizes[&b] && sizes[&b] < sizes[&c], "A < B < C: {} {} {}", sizes[&a], sizes[&b], sizes[&c]);
    assert_eq!(comp(&walk, face(3, 11)), a, "A spans x 2..=3 over the whole depth");
    assert_eq!(comp(&walk, face(7, 0)), b, "B spans x 7..=11 over the whole depth");

    // B's two near faces first, then A's three (z centres 1 m apart).
    let near = [face(8, 0), face(8, 1), face(2, 0), face(2, 4), face(2, 8)];
    let g = choose(&walk, &near, 3, 0.9, RING).expect("a ground");
    assert_eq!((g.component, g.near), (a, true), "A: the only near ground that fits three at 0.9 m");
    assert_eq!(g.size, sizes[&a]);

    // The faces the colony takes there all stand on that one component.
    let taken = spaced(&walk, near.iter().copied().filter(|&s| g.holds(&walk, s)), 3, 0.9, RING);
    assert_eq!(taken.len(), 3);
    assert!(taken.iter().all(|&s| walk.component_of(s) == Some(g.component)), "{taken:?}");

    // A colony of one fits on B (b1), the larger near ground, so B wins over A.
    let g = choose(&walk, &near, 1, 0.9, RING).expect("a ground");
    assert_eq!((g.component, g.near), (b, true), "one colonist fits on B, the larger near ground");
}

/// A start site on top of a rock ledge (a block 1 m tall): the faces near it are the ledge's
/// top (its own small component, nearest the site) and the ground round it. Both fit a colony of
/// two at 0.5 m, so the colony goes on the larger ground below, never the ledge. Rejects taking
/// the first near component that fits (the site's own) instead of the largest.
#[test]
fn a_site_on_a_ledge_puts_the_colony_on_the_larger_ground_below() {
    let mut world = flat_world();
    rock(&mut world, 20..=25, 3..=8, 4);
    let sim = sim_with(world, FloraConfig::default(), FaunaConfig::default());
    let walk = sim.colonist_walk();
    let top_y = SUPPORT_Y + 4;
    let centre = (23.0 * V, 6.0 * V);
    let mut near: Vec<(f64, Site)> = walk
        .nodes()
        .map(|i| walk.faces[i])
        .map(|s| {
            let (x, z) = ((f64::from(s.x) + 0.5) * V, (f64::from(s.z) + 0.5) * V);
            let dx = (x - centre.0).rem_euclid(RING);
            (dx.min(RING - dx).hypot(z - centre.1), s)
        })
        .filter(|(d, _)| *d <= 2.0)
        .collect();
    near.sort_by(|p, q| p.0.total_cmp(&q.0).then((p.1.x, p.1.z).cmp(&(q.1.x, q.1.z))));
    let near: Vec<Site> = near.into_iter().map(|(_, s)| s).collect();
    let ledge = comp(&walk, near[0]);
    assert_eq!(near[0].y, top_y, "the nearest face is the ledge's top");
    let below = comp(&walk, face(10, 6));
    assert_ne!(ledge, below, "the ledge is a ground of its own");
    assert!(near.iter().any(|&s| walk.component_of(s) == Some(below)), "the ground below is near too");
    let ledge_faces: Vec<Site> = near.iter().copied().filter(|&s| walk.component_of(s) == Some(ledge)).collect();
    assert_eq!(spaced(&walk, ledge_faces.iter().copied(), 2, 0.5, RING).len(), 2, "two fit on the ledge too");

    let g = choose(&walk, &near, 2, 0.5, RING).expect("a ground");
    assert_eq!((g.component, g.near), (below, true), "the larger ground below, not the ledge");
    let taken = spaced(&walk, near.iter().copied().filter(|&s| g.holds(&walk, s)), 2, 0.5, RING);
    assert_eq!(taken.len(), 2);
    assert!(taken.iter().all(|s| s.y == SUPPORT_Y && walk.component_of(*s) == Some(below)), "{taken:?}");
}

/// Spacing is "at least spacing_m" (inclusive) and measured round the ring: x 0 and x 31 are
/// neighbours through the seam (0.25 m), not 7.75 m apart. A colony of two on exactly those
/// faces fits at spacing equal to their distance, and falls back (near = false) just above it.
#[test]
fn spacing_is_inclusive_and_wraps_round_the_ring() {
    let sim = sim_with(flat_world(), FloraConfig::default(), FaunaConfig::default());
    let walk = sim.colonist_walk();
    // Four voxels apart in x: 1.0 m.
    let pair = [face(2, 6), face(6, 6)];
    assert_eq!(spaced(&walk, pair, 2, 1.0, RING), pair.to_vec(), "exactly 1.0 m apart: both");
    assert_eq!(spaced(&walk, pair, 2, 1.0 + 1e-9, RING), vec![pair[0]], "just over: the first only");
    // Through the seam: 0.25 m.
    let seam = [face(0, 6), face(W - 1, 6)];
    assert_eq!(spaced(&walk, seam, 2, 0.25, RING).len(), 2, "0.25 m round the ring: both at 0.25");
    assert_eq!(spaced(&walk, seam, 2, 0.3, RING), vec![seam[0]], "the seam neighbours are 0.25 m apart, not 7.75 m");
    // `count` caps what is taken.
    assert_eq!(spaced(&walk, pair, 1, 0.0, RING), vec![pair[0]]);

    let g = choose(&walk, &pair, 2, 1.0, RING).expect("a ground");
    assert!(g.near, "two fit at exactly their spacing");
    let g = choose(&walk, &pair, 2, 1.0 + 1e-9, RING).expect("a ground");
    assert!(!g.near, "just over their spacing nothing near fits: the fallback");
    let g = choose(&walk, &seam, 2, 0.3, RING).expect("a ground");
    assert!(!g.near, "the seam pair is too close at 0.3 m");
}

/// Nothing near fits (or nothing is near): the world's largest component, marked not near.
#[test]
fn with_nothing_near_that_fits_the_ground_is_the_worlds_largest() {
    let mut world = flat_world();
    walls(&mut world, &[0, 5, 13]);
    let sim = sim_with(world, FloraConfig::default(), FaunaConfig::default());
    let walk = sim.colonist_walk();
    let largest = comp(&walk, face(20, 6));
    let max = walk.sizes().values().copied().max().unwrap();
    assert_eq!(walk.sizes()[&largest], max, "C is the world's largest");
    // A and B near but a colony of 200 at 0.25 m fits on neither (A 24 nodes, B 60).
    let near: Vec<Site> = (0..D).flat_map(|z| [face(2, z), face(3, z), face(9, z)]).collect();
    let g = choose(&walk, &near, 200, 0.25, RING).expect("a ground");
    assert_eq!((g.component, g.near, g.size), (largest, false, max));
    let g = choose(&walk, &[], 1, 0.0, RING).expect("a ground");
    assert_eq!((g.component, g.near), (largest, false), "no near faces at all");
}

// ---------------------------------------------------------------------------------------------
// The store gates. Walls at x 12 and 24 split the ring: x 25..=11 (the colonists' side, west)
// and x 13..=23 (east).
// ---------------------------------------------------------------------------------------------

/// A butcher designation (not yet running) whose only store is across the wall is not taken:
/// it stays Open and its no_reachable_store count rises; a store on the carcass's side lets the
/// colonist take it. Rejects a missing butcher arm in the gate.
#[test]
fn a_butcher_with_its_only_store_across_the_wall_waits_for_one_on_its_ground() {
    let mut flora = FloraConfig::default();
    flora.carrion_decomposition = 0.0;
    let mut world = flat_world();
    walls(&mut world, &[12, 24]);
    let mut sim = sim_with(world, flora, FaunaConfig::default());
    let site = carcass(&mut sim, 9, 6);
    let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
    place_store(sim.fauna_mut(), ground(18, 6), V, 1e6).expect("a store across the wall");
    let d = jobs::butcher::designate(sim.fauna_mut(), site).expect("a butcher designation");
    for t in 0..200 {
        sim.step();
        assert_ne!(job_kind(&sim, colonist), JobKind::Butcher, "tick {t}: butcher taken with no store on its ground");
    }
    assert_eq!(status(&sim, d), Some(Status::Open));
    assert!(no_store_count(&sim, d) > 0, "counted no_reachable_store");
    place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).expect("a store on the carcass's side");
    let taken = (0..100).any(|_| {
        sim.step();
        job_kind(&sim, colonist) == JobKind::Butcher
    });
    assert!(taken, "with a store on its ground the butcher is taken");
}

/// The gate asks for room for one whole load: a store on the fell's side with room just under
/// one wood load (in organic units) doesn't open it; a second store there with room for exactly
/// one load does. Rejects a gate that checks the component but not the room, or that wants
/// more than one load.
#[test]
fn a_fell_needs_a_store_with_room_for_one_whole_load_on_its_ground() {
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.fell_s = 0.2;
    let lot = wood_load(&config);
    let mut world = flat_world();
    walls(&mut world, &[12, 24]);
    let mut sim = sim_with(world, FloraConfig::default(), config);
    let site = face(9, 6);
    let id = stand(&mut sim, site);
    let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
    // FOOD-STAPLE-3: one haul's load is the stump's lots up to the colonist's carried load (at
    // least one whole lot), never more than the fell's harvested wood.
    let wood = sim.flora().view().stand_at(site).expect("standing").wood;
    let one = meat_load(&sim, colonist).max(lot).min(wood * sim.flora().config().fell_wood_fraction);
    assert!(one > 0.0);
    place_store(sim.fauna_mut(), ground(3, 6), V, one * (1.0 - 1e-6)).expect("a store just short of one load");
    let d = jobs::fell::designate(sim.fauna_mut(), id, site).expect("a fell designation");
    for t in 0..200 {
        sim.step();
        assert_ne!(job_kind(&sim, colonist), JobKind::Fell, "tick {t}: fell taken with no room for a load");
    }
    assert_eq!(status(&sim, d), Some(Status::Open));
    assert!(no_store_count(&sim, d) > 0, "counted no_reachable_store");
    place_store(sim.fauna_mut(), ground(4, 2), V, one).expect("a store with room for exactly one load");
    let taken = (0..100).any(|_| {
        sim.step();
        job_kind(&sim, colonist) == JobKind::Fell || status(&sim, d) != Some(Status::Open)
    });
    assert!(taken, "room for exactly one load opens the fell");
}

/// A hunt whose only store on the hunter's side has no room for one meat load stays open and
/// is counted; the grazer is never struck. Rejects a missing hunt arm, or one that checks the
/// component and not the room.
#[test]
fn a_hunt_with_only_a_full_store_on_the_hunters_ground_stays_open() {
    let config = FaunaConfig::default();
    let mut sim = sim_with(flat_world(), FloraConfig::default(), config);
    let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    let one = meat_load(&sim, colonist);
    assert!(one > 0.0);
    let grazer = match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x: 9, y: SUPPORT_Y, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("a grazer: {other:?}"),
    };
    place_store(sim.fauna_mut(), ground(3, 6), V, one * (1.0 - 1e-6)).expect("a store just short of one meat load");
    let d = jobs::hunt::designate(sim.fauna_mut(), grazer).expect("a hunt designation");
    for t in 0..100 {
        sim.step();
        assert_ne!(job_kind(&sim, colonist), JobKind::Hunt, "tick {t}: hunt taken with no room for a meat load");
    }
    assert_eq!(status(&sim, d), Some(Status::Open));
    assert!(no_store_count(&sim, d) > 0, "counted no_reachable_store");
    assert!(sim.fauna().view().animals.iter().any(|a| a.id == grazer), "the grazer lives");
}

/// The no_reachable_store count belongs to the blocked designation, and grows at most once per
/// idle colonist per assignment pass (one pass per tick). Fell X on the colonists' side has its
/// only store across the wall (blocked); fell Y across the wall has that store on its own side
/// (not store-blocked, only unreachable): Y's count stays 0. Rejects counting on every open
/// designation (the `note` pattern) or several times per pass.
#[test]
fn no_reachable_store_counts_only_the_blocked_designation_at_most_once_per_colonist_pass() {
    let mut world = flat_world();
    walls(&mut world, &[12, 24]);
    let mut sim = sim_with(world, FloraConfig::default(), FaunaConfig::default());
    let (sx, sy) = (face(9, 6), face(16, 6));
    let (x_stand, y_stand) = (stand(&mut sim, sx), stand(&mut sim, sy));
    let first = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
    place_store(sim.fauna_mut(), ground(18, 6), V, 1e6).expect("a store east");
    let x = jobs::fell::designate(sim.fauna_mut(), x_stand, sx).expect("fell X");
    let y = jobs::fell::designate(sim.fauna_mut(), y_stand, sy).expect("fell Y");
    let n = 120u32;
    for _ in 0..n {
        sim.step();
    }
    assert_ne!(job_kind(&sim, first), JobKind::Fell);
    let one = no_store_count(&sim, x);
    assert!(one > 0 && one <= n, "X counted, at most once per pass with one colonist: {one} in {n} ticks");
    assert_eq!(no_store_count(&sim, y), 0, "Y is not store-blocked and is not counted");
    assert_eq!((status(&sim, x), status(&sim, y)), (Some(Status::Open), Some(Status::Open)));

    // A second idle colonist on the same side: what one pass adds.
    sim.spawn_colonist(At::Face { x: 4, y: SUPPORT_Y, z: 3 }, 0.0).expect("a second colonist");
    for _ in 0..n {
        sim.step();
    }
    let two = no_store_count(&sim, x) - one;
    eprintln!("no_reachable_store on X: one colonist {one} / {n} ticks; two colonists +{two} / {n} ticks");
    assert!(two <= 2 * n, "at most once per idle colonist per pass: +{two} in {n} ticks");
    assert_eq!(no_store_count(&sim, y), 0, "Y still uncounted");
}

/// A butcher running when its only store goes out of reach (walls rise between carcass and
/// store mid-cut): the cut is set down loose, and the material is exact through it: the pool's
/// loss (organic, mineral, energy) is the colony's from_flora take and the loose cut's content.
/// The colonist doesn't take the butcher again while no store is reachable, and the designation
/// stays Open.
#[test]
fn a_cut_set_down_for_want_of_a_store_keeps_its_material_exact_and_is_not_retaken() {
    let mut flora = FloraConfig::default();
    flora.carrion_decomposition = 0.0;
    let config = FaunaConfig::default();
    let mut sim = sim_with(flat_world(), flora, config);
    let site = carcass(&mut sim, 9, 6);
    let pool = |sim: &Sim| sim.fauna().view().remains.iter().find(|r| r.id == site).map_or((0.0, 0.0, 0.0), |r| (r.held.organic, r.held.mineral, r.held.energy));
    let pool0 = pool(&sim);
    // A load well under the pool: the pool can't be spent by one cut.
    let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
    set_meat_load(&mut sim, colonist, pool0.0 / 5.0);
    // FOOD-STAPLE-3: work is paced per unit of the cut; one second for this one.
    sim.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 1.0 / (pool0.0 / 5.0);
    place_store(sim.fauna_mut(), ground(18, 6), V, 1e6).expect("a store, reachable for now");
    let d = jobs::butcher::designate(sim.fauna_mut(), site).expect("a butcher designation");
    let working = (0..600).any(|_| {
        sim.step();
        cubarium_voxel_colony::colonist(sim.fauna(), colonist).is_some_and(|(_, j, _, _)| j.kind == JobKind::Butcher && j.phase == Phase::Work)
    });
    assert!(working, "the colonist took the butcher job and reached the carcass");
    walls(sim.world_mut(), &[12, 24]);
    let mut dropped_at = None;
    let mut held = false;
    for t in 0..600u64 {
        sim.step();
        let (_, job, carry, _) = cubarium_voxel_colony::colonist(sim.fauna(), colonist).expect("the colonist");
        if held && carry.load.is_none() {
            dropped_at.get_or_insert(t);
        }
        held = carry.load.is_some();
        if let Some(at) = dropped_at {
            assert!(t == at || job.kind != JobKind::Butcher, "tick {t}: the butcher was taken again after the drop at {at}");
        }
    }
    assert!(dropped_at.is_some(), "the cut was set down");
    let s = state(sim.fauna());
    assert_eq!(s.items.0.len(), 1, "one loose cut");
    let cubarium_voxel_colony::Stock::Bio { amount, .. } = s.items.0[0].stock.stock else { panic!("a meat cut: {:?}", s.items.0[0].stock.stock) };
    let taken = cubarium_voxel_colony::ledger(sim.fauna()).from_fauna;
    let pool1 = pool(&sim);
    let tol = |x: f64| 1e-12 * x.abs().max(1.0);
    eprintln!("pool {pool0:?} -> {pool1:?}; cut {amount:?}; from_fauna {taken:?}");
    assert!(amount.organic > 0.0);
    for (name, lost, cut, booked) in [
        ("organic", pool0.0 - pool1.0, amount.organic, taken.organic),
        ("mineral", pool0.1 - pool1.1, amount.mineral, taken.mineral),
        ("energy", pool0.2 - pool1.2, amount.energy, taken.energy),
    ] {
        assert!((lost - cut).abs() <= tol(pool0.0.max(pool0.2)), "{name}: the pool lost {lost}, the cut holds {cut}");
        assert!((booked - cut).abs() <= tol(pool0.0.max(pool0.2)), "{name}: from_fauna booked {booked}, the cut holds {cut}");
    }
    assert_eq!(status(&sim, d), Some(Status::Open), "the designation stays open");
}
