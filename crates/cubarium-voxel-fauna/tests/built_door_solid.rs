//! MAT-BUILT-TESTS (independent pass on MAT-BUILT, colony P1): **a door is solid to every
//! wild body and every route**, as the plan makes it by default (`design/colony-p1-plan-
//! 2026-10-21.md` §2.6.1, §10 dispositions 5-6): a wild body's motion checks solid overlap,
//! not route permission, so a door has to be solid to stop a step or a flight; and route
//! caches patch only on solid-version moves, so Air<->Door must move it.
//!
//! - Every founder walking at full effort into a tall barrier moves tick for tick exactly as
//!   it does against a rock barrier of the same shape when the barrier is a door (or a wall),
//!   while with no barrier at all a non-climber crosses where the barrier stood (so the
//!   barrier is seen).
//! - A **warm** route L0, patched through Air -> Door -> Air in a doorway and Rock -> Door and
//!   Door -> Wall, equals a fresh build after every update, equals the graph of the same
//!   doorway filled with rock, and splits or joins the two sides for a lineage that does not
//!   climb as the doorway shuts or opens.
//!
//! The colonist's own passage through a door is DOOR-ROUTE's (`passes_doors`): it alone is
//! left out of the door comparison (its wall comparison stays), and DOOR-ROUTE's own tests
//! check that it walks through a door.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use cubarium_voxel_fauna::{
    Actions, Animal, Command as FaunaCommand, Fauna, FaunaConfig, Founder, RouteL0, RouteTerrain,
    RouteUpdate, Scripted, StartingStores,
};

const EAST: f64 = std::f64::consts::FRAC_PI_2;
const V: f64 = 0.25;

fn set(w: &mut World, x: i64, y: u32, z: u32, m: Material) {
    w.apply(WorldCommand::SetMaterial { x, y, z, material: m });
}

/// A strip `width × depth`, `height` tall, 0.25 m voxels, bedrock at `y = 0` and soil at
/// `y = 1..=2` (support faces at `y = 2`), no day clock.
fn ground(width: u32, depth: u32, height: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width,
        height,
        depth,
        voxel_m: V,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        day: cubarium_voxel::weather::DayClock {
            mode: cubarium_voxel::weather::DayMode::Off,
            ..Default::default()
        },
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            set(&mut world, x, 0, z, Material::Bedrock);
            for y in 1..=2 {
                set(&mut world, x, y, z, Material::Soil);
            }
        }
    }
    world
}

// ------------------------------------------------------------------ bodies

const BARRIER_X: i64 = 28;

/// [`ground`] 64 × 16 × 24 with a barrier of `m` at `x = BARRIER_X`, `y = 3..=22`, across
/// every `z` (`m == Air`: no barrier).
fn barrier_world(m: Material) -> World {
    let mut w = ground(64, 16, 24);
    if m != Material::Air {
        for z in 0..16 {
            for y in 3..=22 {
                set(&mut w, BARRIER_X, y, z, m);
            }
        }
    }
    w
}

/// `founder` introduced at column (8, 8) facing east, full stores, holding full forward
/// effort, stepped 240 ticks (12 s): its record after every tick, or `None` when the
/// fixture cannot introduce it there.
fn walk(world: &World, founder: Founder) -> Option<Vec<Option<Animal>>> {
    let mut fauna = Fauna::new(FaunaConfig::default());
    fauna.set_births_enabled(false);
    let id = fauna.view().ledger.births;
    if !fauna.apply(
        world,
        FaunaCommand::IntroduceFounder { x: 8, z: 8, founder, stores: StartingStores::FULL, heading_rad: EAST },
    ) {
        return None;
    }
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 1.0, turn: 0.0, feed: 0.0 }]))));
    let mut flora = Flora::new(FloraConfig::default());
    let mut track = Vec::with_capacity(240);
    for _ in 0..240 {
        fauna.step(world, &mut flora);
        track.push(fauna.view().animal(id).copied());
    }
    Some(track)
}

/// Every founder against a door barrier moves exactly as against a rock one, and against a
/// wall barrier too: the same record (pose, site, mobility, stores) after every tick. And a
/// non-climbing walker, with no barrier, passes the barrier's column, where with rock it never
/// does, so the barrier is in its way. Catches: a door (or wall) void or half-solid to the
/// motor's overlap test, a flyer passing through it, the climb rule treating it apart from
/// rock, and any per-material special case in the body's motion.
#[test]
fn every_founder_moves_against_a_door_exactly_as_against_rock() {
    let (rock, door, wall, open) = (
        barrier_world(Material::Rock),
        barrier_world(Material::Door),
        barrier_world(Material::StoneWall),
        barrier_world(Material::Air),
    );
    let c = FaunaConfig::default();
    let mut compared = Vec::new();
    for founder in Founder::ALL {
        let Some(on_rock) = walk(&rock, founder) else {
            eprintln!("{founder:?}: not introduced on the strip, skipped");
            continue;
        };
        let on_door = walk(&door, founder).expect("introduced on rock, so on the door world too");
        let on_wall = walk(&wall, founder).expect("introduced on rock, so on the wall world too");
        for (t, (r, (d, w))) in on_rock.iter().zip(on_door.iter().zip(&on_wall)).enumerate() {
            // DOOR-ROUTE: the lineage that passes doors walks through this one.
            if founder != Founder::Colonist {
                assert_eq!(d, r, "{founder:?} tick {}: against a door it moved otherwise than against rock", t + 1);
            }
            assert_eq!(w, r, "{founder:?} tick {}: against a wall it moved otherwise than against rock", t + 1);
        }
        compared.push(founder);
    }
    assert!(compared.len() >= 6, "too few founders could be compared: {compared:?}");

    // The barrier is seen: a walker that does not climb crosses its column only when it is
    // not there.
    let browser = Founder::Browser;
    assert!(!c.founder(browser).climbs_walls, "fixture: the browser does not climb walls");
    let barrier_m = BARRIER_X as f64 * V;
    let furthest = |track: &[Option<Animal>]| track.iter().flatten().map(|a| a.pose.x).fold(f64::MIN, f64::max);
    let blocked = furthest(&walk(&door, browser).expect("browser"));
    let free = furthest(&walk(&open, browser).expect("browser"));
    assert!(blocked < barrier_m, "a browser walked through a door: reached x = {blocked} m, the door is at {barrier_m} m");
    assert!(free > barrier_m + V, "with no barrier the browser never reached its column (x = {free} m): the test cannot see a block");
}

// ------------------------------------------------------------------ routes

/// [`ground`] 32 × 12 × 16 cut in two by rock walls across every `z` at `x = 8` and
/// `x = 24`, `y = 3..=12`, with a six-voxel doorway in the wall at `x = 8`, `z = 3..=8`.
fn walled() -> World {
    let mut w = ground(32, 12, 16);
    for z in 0..12 {
        for y in 3..=12 {
            set(&mut w, 24, y, z, Material::Rock);
            if !(3..=8).contains(&z) {
                set(&mut w, 8, y, z, Material::Rock);
            }
        }
    }
    w
}

/// The doorway's cells, every one set to `m`.
fn fill(w: &mut World, m: Material) {
    for z in 3..=8 {
        for y in 3..=12 {
            set(w, 8, y, z, m);
        }
    }
}

/// The lineages here: a climber, a flyer's walking graph, a mid body and the colonist.
const LINEAGES: [Founder; 4] = [Founder::Blind, Founder::Bellwing, Founder::Browser, Founder::Colony];

/// Each lineage's whole terrain graph, freshly built on `world`.
fn fresh(world: &World, c: &FaunaConfig) -> Vec<cubarium_voxel_fauna::RouteGraph> {
    let view = world.view();
    LINEAGES
        .iter()
        .map(|&f| RouteTerrain::for_walking(&view, c.founder(f), c.route_clearance_m, c.route_line_clearance_m).whole())
        .collect()
}

/// Each lineage's whole terrain graph read off the warm L0.
fn warm(world: &World, l0: &RouteL0, c: &FaunaConfig) -> Vec<cubarium_voxel_fauna::RouteGraph> {
    let view = world.view();
    LINEAGES.iter().enumerate().map(|(s, &f)| l0.terrain(&view, s, c.founder(f)).whole()).collect()
}

/// Whether the ground either side of the doorway wall (x = 4 and x = 16, slab z = 5) is one
/// component in `g`.
fn joined(g: &cubarium_voxel_fauna::RouteGraph) -> bool {
    let (a, b) = (g.component_of(Site { x: 4, y: 2, z: 5 }), g.component_of(Site { x: 16, y: 2, z: 5 }));
    a.is_some() && a == b
}

/// A warm L0 through Air -> Door -> Air in the doorway, then Rock -> Door -> Wall: every edit
/// is noticed (the update is never `Unchanged`), the patched graphs equal a fresh build every
/// time, a shut door gives exactly the graph of a rock-filled doorway, and a lineage that does
/// not climb is split by the shut door and joined again when it opens. Catches the plan's
/// disposition 5: a door edit that does not move the solid version leaves a warm route open
/// through a shut door (or shut through an open one).
#[test]
fn a_warm_route_graph_shuts_at_a_door_and_opens_when_it_goes() {
    let c = FaunaConfig::default();
    let climbs: Vec<bool> = LINEAGES.iter().map(|&f| c.founder(f).climbs_walls).collect();
    assert!(climbs.iter().any(|&k| !k), "fixture: some lineage does not climb");
    let mut world = walled();
    let phys: Vec<_> = LINEAGES.iter().map(|&f| c.founder(f)).collect();
    let mut l0 = RouteL0::for_walking(&world.view(), &phys, c.route_clearance_m, c.route_line_clearance_m, 1);
    let open = warm(&world, &l0, &c);
    let open_joined: Vec<bool> = open.iter().map(joined).collect();
    assert!(
        open_joined.iter().zip(&climbs).any(|(&j, &k)| j && !k),
        "fixture: the open doorway joins the two sides for some lineage that does not climb ({open_joined:?})"
    );
    let rock_filled = {
        let mut w = walled();
        fill(&mut w, Material::Rock);
        fresh(&w, &c)
    };

    let step = |world: &mut World, l0: &mut RouteL0, m: Material, what: &str| -> Vec<cubarium_voxel_fauna::RouteGraph> {
        fill(world, m);
        let u = l0.update(&world.view(), 1);
        assert!(u != RouteUpdate::Unchanged, "{what}: the warm L0 did not notice the edit");
        let got = warm(world, l0, &c);
        for ((g, f), &lineage) in got.iter().zip(fresh(world, &c)).zip(&LINEAGES) {
            if let Some(d) = g.differs_from(&f) {
                panic!("{what}: {lineage:?}'s patched graph differs from a fresh build: {d}");
            }
        }
        got
    };

    let shut = step(&mut world, &mut l0, Material::Door, "Air -> Door");
    for ((g, r), &lineage) in shut.iter().zip(&rock_filled).zip(&LINEAGES) {
        if let Some(d) = g.differs_from(r) {
            panic!("a shut door's graph is not a rock doorway's for {lineage:?}: {d}");
        }
    }
    for (i, &lineage) in LINEAGES.iter().enumerate() {
        if open_joined[i] && !climbs[i] {
            assert!(!joined(&shut[i]), "{lineage:?}: its route still crosses a shut door");
        }
    }
    let reopened = step(&mut world, &mut l0, Material::Air, "Door -> Air");
    for (i, &lineage) in LINEAGES.iter().enumerate() {
        assert_eq!(joined(&reopened[i]), open_joined[i], "{lineage:?}: the doorway opened again");
    }
    step(&mut world, &mut l0, Material::Rock, "Air -> Rock");
    for (m, what) in [(Material::Door, "Rock -> Door"), (Material::StoneWall, "Door -> Wall")] {
        let got = step(&mut world, &mut l0, m, what);
        for ((g, r), &lineage) in got.iter().zip(&rock_filled).zip(&LINEAGES) {
            if let Some(d) = g.differs_from(r) {
                panic!("{what}: {lineage:?}'s graph is not the rock doorway's: {d}");
            }
        }
    }
}
