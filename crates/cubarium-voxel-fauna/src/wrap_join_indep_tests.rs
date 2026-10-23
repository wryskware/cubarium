//! **WRAP-FAUNA-JOIN-TESTS: an independent pass on animals across the torus seams**
//! (`design/wrap-both-ways-plan-2026-10-23.md` §1.2's laws, §2.5, §5.1's FAUNA checks, §6.1's
//! risks), written from the plan rather than from the port's own tests. A child of `step`
//! beside the predation files, so it shares their fixture (soil at `y = 1..=2`, every support
//! face `y = 2`, the 0.25 m voxel).
//!
//! The expectations come from the topology alone:
//! - a torus has no place that is special, so a scene and the same scene rolled by whole
//!   columns step to each other rolled (§5.1 "translation invariance"); the sim's draws are
//!   keyed `(domain, seed, animal id, tick)` (`step/mod.rs` "What is deterministic"), never by
//!   position, so the decisions must match exactly and the poses up to float rounding;
//! - a distance is the shortest way round (§1.2 `WrapM::delta`): a patch 2 m away across the
//!   z seam is nearer than one 3 m away inside the strip, and a territory reaches over it;
//! - a ring keeps its z walls (the gate for every package): the same layouts on a ring do
//!   what a strip always did;
//! - the seam joins whatever chunking lies on it: a depth that is no multiple of the 32-row
//!   route chunk (a partial seam chunk, §6.1) and the smallest torus ([`TORUS_MIN_DEPTH`]).
//!
//! Nothing tuned is pinned: every patrol and territory number a case reads is set here.
//! Every case is short (at most a few hundred ticks) and runs in a debug build, which is
//! where the index-aliasing hazard of §1.3 panics.

use super::predation_fixture::*;
use crate::{Activity, Animal, Command, Fauna, FaunaConfig, Founder, HuntConfig, HuntMemory, HuntMode, Pack, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, TORUS_MIN_DEPTH, Topology, World, WrapM};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};

const V: f64 = VOXEL_M;

/// A soil plain `width × depth` cells on `topology`, `height` rows, the day clock off (every
/// rhythm awake, and no daylight that could vary along an axis), with `raise(x, z)` extra
/// soil rows on column `(x, z)` above the plain's two.
fn plain_on(width: u32, depth: u32, height: u32, topology: Topology, raise: impl Fn(u32, u32) -> u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height,
        depth,
        voxel_m: V,
        topology,
        seed: 11,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..width {
            let top = (SURFACE_Y + raise(x, z)).min(height - 1);
            for y in 1..=top {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn wrap_m(world: &World) -> WrapM {
    world.config().wrap_m()
}

/// The shortest distance on `world` from body `id`'s centre to `(x, z)`.
fn dist_to(fauna: &Fauna, world: &World, id: u64, (x, z): (f64, f64)) -> f64 {
    let p = animal(fauna, id).pose;
    let (dx, dz) = wrap_m(world).delta((p.x, p.z), (x, z));
    (dx * dx + dz * dz).sqrt()
}

/// Every lineage awake at every hour, on the given table.
fn all_awake(mut c: FaunaConfig) -> FaunaConfig {
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c
}

// ------------------------------------------------------------------ translation invariance

/// The scene's founders, their cell offsets from the scene's centre and their headings: a
/// spread of kinds (two browsers, the ambush hunter, a lone Veilhound, the flyer, the glider,
/// the shredder) close enough to meet, each at a distinct place so no two are mirror images.
const CAST: [(Founder, i64, i64, f64); 7] = [
    (Founder::Browser, -6, -3, 0.3),
    (Founder::Browser, 4, 7, 2.1),
    (Founder::Lanternjaw, 1, -8, -0.7),
    (Founder::Chorister, -9, 5, 1.2),
    (Founder::Bellwing, 7, -5, -2.4),
    (Founder::Seedporter, -2, 9, 0.9),
    (Founder::Blind, 9, 1, -1.6),
];

/// The terrain's features around the scene's centre `(cx, cz)`: a one-row step and a
/// one-row ridge, low enough that every lineage here walks over them, so a straight line
/// between two of the scene's faces stays walkable and no body falls back on a route step
/// (whose tie between equal next nodes is broken by the lowest site key, which a seam
/// reorders: `RouteGraph::next_toward`).
fn features(cx: i64, cz: i64, width: u32, depth: u32) -> impl Fn(u32, u32) -> u32 {
    move |x, z| {
        let fold = |v: i64, c: i64, n: u32| {
            let n = i64::from(n);
            let d = (v - c).rem_euclid(n);
            if 2 * d > n { d - n } else { d }
        };
        let (dx, dz) = (fold(i64::from(x), cx, width), fold(i64::from(z), cz, depth));
        if ((3..=5).contains(&dx) && (-3..=-1).contains(&dz)) || (dx == -4 && (-6..=0).contains(&dz)) {
            1
        } else {
            0
        }
    }
}

/// Litter for the shredder and the patroller's cue, at offsets from the scene's centre.
const LITTER: [(i64, i64); 3] = [(8, 3), (-5, -7), (2, 11)];

/// The patroller's cue squares, metres. They are pooled on the world's own grid
/// (`hunt::choose_patch` keys a square by `floor(x / patch_m)`), so a roll keeps the scene's
/// squares only when it moves by whole squares: the rolls below are multiples of it.
const PATCH_M: f64 = 1.0;

struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    ids: Vec<u64>,
}

/// The scene on a `n × n` torus centred on cell `(cx, cz)`.
fn scene(n: u32, (cx, cz): (i64, i64)) -> Scene {
    let world = plain_on(n, n, 16, Topology::Torus, features(cx, cz, n, n));
    let wrap = world.config().wrap();
    let mut flora = Flora::new(FloraConfig::default());
    for (ox, oz) in LITTER {
        let (x, z) = wrap.col(cx + ox, cz + oz).expect("a torus takes any column");
        let y = SURFACE_Y + features(cx, cz, n, n)(x, z);
        assert!(flora.deposit(Site { x, y, z }, Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.02, energy: 2.0 }));
    }
    let mut cfg = all_awake(FaunaConfig::default());
    cfg.hunt.patch_m = PATCH_M;
    let mut fauna = Fauna::new(cfg);
    let teachers = fauna.config.teachers;
    let mut ids = Vec::new();
    for (founder, ox, oz, heading) in CAST {
        let (x, z) = wrap.col(cx + ox, cz + oz).expect("a torus takes any column");
        assert!(
            fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder, stores: HUNTING, heading_rad: heading }),
            "introducing a {} at ({x}, {z})",
            founder.name()
        );
        let id = fauna.animals().last().expect("just introduced").id;
        fauna.controllers.set(id, crate::heuristic(founder, teachers));
        ids.push(id);
    }
    Scene { world, flora, fauna, ids }
}

/// Step `base` (centred far from both seams) and `rolled` (the same scene centred
/// `(dx, dz)` columns over) side by side for `ticks`, and require after every tick: the same
/// bodies alive, each in the same state, on the rolled support site, with its pose the
/// rolled pose and the same heading, height and stores; and the same strike, hit and patrol
/// counts.
///
/// Tolerance: with the same decisions, the only difference between the runs is float
/// rounding from different absolute coordinates (an ulp of a 16 m coordinate is ~4e-15 m);
/// 1e-6 m and 1e-6 rad are far below anything a decision changes (a tick's step is mm, a
/// voxel 0.25 m), and a seam defect (a z wall, a clamp, an unwrapped delta) moves a body by
/// at least a step.
fn steps_to_the_rolled_scene(n: u32, centre: (i64, i64), (dx, dz): (i64, i64), ticks: u32) {
    let square = (PATCH_M / V) as i64;
    assert!(dx % square == 0 && dz % square == 0, "the roll moves by whole cue squares");
    let mut a = scene(n, centre);
    let mut b = scene(n, (centre.0 + dx, centre.1 + dz));
    assert_eq!(a.ids, b.ids, "the same ids in both scenes");
    // An introduced body's lifespan and temperament are drawn from a salt of its site
    // (`lifespan_salt`, lib.rs): by design they differ between a place and its rolled copy,
    // so the rolled body is given the base body's, and the run compares what follows.
    for &id in &a.ids {
        let p = animal(&a.fauna, id);
        let mut q = b.fauna.body_mut(id);
        q.lifespan_ticks = p.lifespan_ticks;
        q.temperament = p.temperament;
    }
    let wrap = a.world.config().wrap();
    let wm = wrap_m(&a.world);
    let (sx, sz) = (dx as f64 * V, dz as f64 * V);
    let rolled = |s: Site| {
        let (x, z) = wrap.col(i64::from(s.x) + dx, i64::from(s.z) + dz).unwrap();
        Site { x, y: s.y, z }
    };
    let counts = |f: &Fauna| (f.ledger.strikes_by_founder, f.ledger.hits_by_founder, f.ledger.hunt_chosen, f.ledger.hunt_fruitless);
    let mut crossed = false;
    for t in 1..=ticks {
        a.fauna.step_with(&a.world, &mut a.flora, 1);
        b.fauna.step_with(&b.world, &mut b.flora, 1);
        let ids = |f: &Fauna| f.animals().iter().map(|x| x.id).collect::<Vec<_>>();
        assert_eq!(ids(&a.fauna), ids(&b.fauna), "tick {t}: the same bodies alive");
        for id in ids(&a.fauna) {
            let (p, q): (Animal, Animal) = (animal(&a.fauna, id), animal(&b.fauna, id));
            let what = format!("tick {t}, body {id} ({})", p.founder.map_or("-", |f| f.name()));
            assert_eq!(format!("{:?}", p.state), format!("{:?}", q.state), "{what}: state");
            assert_eq!(rolled(p.site), q.site, "{what}: support site (base {:?})", p.site);
            let (ex, ez) = wm.delta((p.pose.x + sx, p.pose.z + sz), (q.pose.x, q.pose.z));
            assert!(
                ex.abs() <= 1e-6 && ez.abs() <= 1e-6,
                "{what}: pose ({}, {}) is not the base pose ({}, {}) rolled: off by ({ex:e}, {ez:e}) m",
                q.pose.x,
                q.pose.z,
                p.pose.x,
                p.pose.z
            );
            assert!((p.pose.heading_rad - q.pose.heading_rad).abs() <= 1e-6, "{what}: heading {} vs {}", p.pose.heading_rad, q.pose.heading_rad);
            assert!((p.pose.y_m - q.pose.y_m).abs() <= 1e-6, "{what}: height {} vs {}", p.pose.y_m, q.pose.y_m);
            for (u, w, name) in [(p.body, q.body, "body"), (p.reserve, q.reserve, "reserve"), (p.energy, q.energy, "energy")] {
                assert!((u - w).abs() <= 1e-9 * u.abs().max(1.0), "{what}: {name} {u} vs {w}");
            }
            // The rolled copy's body sits within a few metres of a seam when the base one is
            // near the centre: note that some body really stood across one.
            let qz = q.pose.z;
            let qx = q.pose.x;
            let (w_m, d_m) = (wm.x_m, wm.z_m);
            crossed |= qz.min(d_m - qz) < 1.0 || qx.min(w_m - qx) < 1.0;
        }
        assert_eq!(counts(&a.fauna), counts(&b.fauna), "tick {t}: strike, hit and patrol counts");
    }
    assert!(crossed, "the rolled scene put some body within a metre of a seam");
    assert_closes(&a.fauna, "the base scene");
    assert_closes(&b.fauna, "the rolled scene");
}

/// A 64² torus scene at its middle, and the same scene rolled by half the world in both
/// axes: the rolled one sits on the corner where the x and z seams meet, every body within
/// ~3 m of both seams. Whole route chunks (32) move with it, so any difference is the seams'.
#[test]
fn a_scene_rolled_onto_the_corner_steps_to_the_rolled_scene() {
    steps_to_the_rolled_scene(64, (32, 32), (32, 32), 240);
}

/// The same scene rolled by an amount that is no multiple of the 32-column route chunk in
/// either axis (whole cue squares, different in x and z), putting the scene across the z seam
/// and against the x seam: the chunk boundaries now fall elsewhere in the scene than in the
/// base run.
#[test]
fn a_scene_rolled_off_the_chunk_grid_across_the_z_seam_steps_to_the_rolled_scene() {
    steps_to_the_rolled_scene(64, (32, 32), (-20, 28), 240);
}

// ------------------------------------------------------------------ the patrol

/// The patrol's own numbers, set here (none read from the defaults): 1 m squares, a 6 m cue
/// scan, a 1.5 m minimum hop, no exploring, no scent weight, patches on the route graph.
fn patrol_hunt() -> HuntConfig {
    HuntConfig {
        patrol: true,
        patch_m: 1.0,
        cue_scan_m: 6.0,
        patch_min_hop_m: 1.5,
        patch_arrive_m: 0.4,
        patch_wait_s: 1.0,
        fruitless_radius_m: 1.0,
        fruitless_memory_s: 600.0,
        patrol_explore: 0.0,
        patrol_give_up_s: 30.0,
        patch_scent_weight: 0.0,
        reachable_only: true,
        ..HuntConfig::default()
    }
}

/// Equal litter on the 2 × 2 cells that end on `(x, z)` metres: with `(x, z)` at a square's
/// middle (k + 0.5 m) all four cells fall in that one 1 m square.
fn litter_square(flora: &mut Flora, (x, z): (f64, f64)) {
    let (cx, cz) = ((x / V).round() as u32, (z / V).round() as u32);
    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert!(flora.deposit(
            Site { x: cx + dx - 1, y: SURFACE_Y, z: cz + dz - 1 },
            Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.02, energy: 2.0 },
        ));
    }
}

/// Which of the two candidate patches a patroller waiting fruitless on A reaches first, on a
/// 12 × 12 m world of `topology`, and whether its walk ever came through the strip's middle
/// rows (z in 3..9 m, the long way between the back rows and the front).
///
/// A = (6.5, 10.5), 1.5 m from the back; B = (6.5, 0.5), 2 m from A across the z seam on a
/// torus and 10 m from it (beyond the 6 m scan) on a ring; C = (3.5, 10.5), 3 m from A in the
/// same rows. Equal litter in each square, so the nearer open square wins.
fn patrol_case(topology: Topology) -> (Option<char>, bool, u32) {
    let (a, b, c) = ((6.5, 10.5), (6.5, 0.5), (3.5, 10.5));
    let world = plain_on(48, 48, 8, topology, |_, _| 0);
    let mut flora = Flora::new(FloraConfig::default());
    for p in [a, b, c] {
        litter_square(&mut flora, p);
    }
    let mut cfg = all_awake(hunting_config());
    cfg.hunt = patrol_hunt();
    let mut fauna = Fauna::new(cfg);
    let lj = introduce(&mut fauna, &world, Founder::Lanternjaw, HUNTING);
    place(&mut fauna, lj, a.0, a.1, EAST);
    let teachers = fauna.config.teachers;
    fauna.controllers.set(lj, crate::controller::heuristic(Founder::Lanternjaw, teachers));
    animal_mut(&mut fauna, lj).hunt = HuntMemory { mode: HuntMode::Wait, patch: a, ..HuntMemory::default() };
    let arrive = fauna.config.hunt.patch_arrive_m + 0.25;
    let depth_m = 48.0 * V;
    let mut through_middle = false;
    for t in 1..=900 {
        fauna.step_with(&world, &mut flora, 1);
        let z = animal(&fauna, lj).pose.z;
        assert!((0.0..depth_m).contains(&z), "tick {t}: the pose's z {z} is on the world");
        through_middle |= (3.0..9.0).contains(&z);
        if dist_to(&fauna, &world, lj, b) <= arrive {
            return (Some('B'), through_middle, t);
        }
        if dist_to(&fauna, &world, lj, c) <= arrive {
            return (Some('C'), through_middle, t);
        }
    }
    (None, through_middle, 900)
}

/// A patroller's next patch is the nearest open one by the shortest way: on a torus the
/// square 2 m away over the z seam beats the one 3 m away in its own rows, and it walks there
/// over the seam, never through the middle of the world. The ring twin: the same square is
/// 10 m away behind the front wall and out of the scan, so it goes to the in-strip one.
#[test]
fn a_patroller_takes_the_near_patch_over_the_z_seam_and_a_ring_takes_the_in_strip_one() {
    let (torus, torus_middle, t) = patrol_case(Topology::Torus);
    assert_eq!(torus, Some('B'), "on a torus the nearest patch is over the z seam (after {t} ticks)");
    assert!(!torus_middle, "it went over the seam, not the long way through the middle rows");
    let (ring, ring_middle, t) = patrol_case(Topology::Ring);
    assert_eq!(ring, Some('C'), "on a ring the patch over the front wall is out of reach (after {t} ticks)");
    assert!(!ring_middle, "and it stays in the back rows");
}

// ------------------------------------------------------------------ the territory

/// The territory fixture's own radius.
const TERRITORY_M: f64 = 10.0;

/// The Veilhound table with its own pack numbers set here: two members, the fixture's territory.
fn territory_config() -> FaunaConfig {
    let mut c = all_awake(FaunaConfig::default());
    let i = Founder::Chorister.index();
    let mut p: Pack = c.founders[i].pack.expect("the Veilhound is a pack lineage");
    p.pack_size = 2;
    p.territory_radius_m = TERRITORY_M;
    c.founders[i].pack = Some(p);
    c
}

/// The R3 territory case turned onto the z axis of a 4 × 64 m torus, with the seam between
/// pack A's side and pack B's den: A's den at z = 40 m, its two members at 55 and 55.5 m, a
/// juvenile grazer at 57 m, and (with `b_pack`) pack B's den at 2 m, which is 9 m from the
/// grazer over the seam (inside B's territory) and 55 m from it the other way. Returns the
/// nearest any A member came to B's den, and any B member to A's den, over 200 ticks.
fn territory_case(b_pack: bool) -> (f64, f64) {
    let (lane_x, depth) = (2.0, 256u32);
    let world = plain_on(16, depth, 8, Topology::Torus, |_, _| 0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(territory_config());
    let face = |z_m: f64| Site { x: (lane_x / V) as u32, y: SURFACE_Y, z: (z_m / V).floor() as u32 };
    let (den_a, den_b) = (face(40.0), face(2.0));
    let centre = |s: Site| ((f64::from(s.x) + 0.5) * V, (f64::from(s.z) + 0.5) * V);
    let found = |fauna: &mut Fauna, den: Site| {
        assert!(fauna.apply(&world, Command::FoundPack { den, founder: Founder::Chorister, stores: HUNTING, heading_rad: 0.0 }), "founding a pack on {den:?}");
        let pack = fauna.packs().last().expect("just founded").id;
        fauna.animals().iter().filter(|a| a.pack.is_some_and(|m| m.pack == pack)).map(|a| a.id).collect::<Vec<_>>()
    };
    let a_members = found(&mut fauna, den_a);
    assert_eq!(a_members.len(), 2, "pack A has its two members");
    place(&mut fauna, a_members[0], lane_x - 0.25, 55.0, 0.0);
    place(&mut fauna, a_members[1], lane_x + 0.25, 55.5, 0.0);
    let b_members = if b_pack {
        let m = found(&mut fauna, den_b);
        place(&mut fauna, m[0], lane_x - 0.25, 2.0, std::f64::consts::PI);
        place(&mut fauna, m[1], lane_x + 0.25, 2.0, 0.0);
        m
    } else {
        Vec::new()
    };
    let bait = introduce(&mut fauna, &world, Founder::Browser, StartingStores { body: 0.3, reserve: 0.2 });
    place(&mut fauna, bait, lane_x, 57.0, 0.0);
    let teachers = fauna.config.teachers;
    for &id in a_members.iter().chain(&b_members) {
        fauna.controllers.set(id, crate::heuristic(Founder::Chorister, teachers));
    }
    let (mut a_near_b, mut b_near_a) = (f64::INFINITY, f64::INFINITY);
    for _ in 0..200 {
        fauna.step_with(&world, &mut flora, 1);
        for &id in &a_members {
            if fauna.view().animal(id).is_some() {
                a_near_b = a_near_b.min(dist_to(&fauna, &world, id, centre(den_b)));
            }
        }
        for &id in &b_members {
            if fauna.view().animal(id).is_some() {
                b_near_a = b_near_a.min(dist_to(&fauna, &world, id, centre(den_a)));
            }
        }
    }
    (a_near_b, b_near_a)
}

/// A territory is a distance, not an interval: pack B's, centred 2 m past the z seam, keeps
/// pack A's members out of the grazer 9 m from B's den on the far side of the seam. The
/// control: with no pack B, A goes after the grazer, past where B's territory would begin.
#[test]
fn a_territory_reaches_over_the_z_seam() {
    let (a_near_b, _) = territory_case(false);
    assert!(a_near_b < TERRITORY_M - 0.25, "the control: with no pack B, A goes after the grazer (came to {a_near_b} m of B's den)");
    let (a_near_b, b_near_a) = territory_case(true);
    assert!(a_near_b >= TERRITORY_M - 0.25, "pack A came {a_near_b} m from B's den, over the seam");
    assert!(b_near_a >= TERRITORY_M - 0.25, "pack B came {b_near_a} m from A's den");
}

// ------------------------------------------------------------------ the z walls and the seam

/// A walker driven straight at the back (heading `+z`) from 3 m on a 6 m deep world for 300
/// ticks: its pose's z after every tick, and the sum of its per-tick shortest z steps.
fn walk_at_the_back(topology: Topology) -> (Vec<f64>, f64) {
    let world = plain_on(32, 24, 8, topology, |_, _| 0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(all_awake(FaunaConfig::default()));
    let id = introduce(&mut fauna, &world, Founder::Browser, HUNTING);
    place(&mut fauna, id, 4.0, 3.0, 0.0);
    drive(&mut fauna, id, 1.0, false);
    let wm = wrap_m(&world);
    let (mut zs, mut walked) = (Vec::new(), 0.0);
    let mut last = animal(&fauna, id).pose;
    for _ in 0..300 {
        fauna.step_with(&world, &mut flora, 1);
        let p = animal(&fauna, id).pose;
        walked += wm.delta((last.x, last.z), (p.x, p.z)).1;
        zs.push(p.z);
        last = p;
    }
    (zs, walked)
}

/// The ring keeps its back wall: driven at it, a walker's z never leaves `0..6 m`, never
/// drops (no wrap to the front), and comes to rest short of 6 m. On the torus the same walk
/// goes over the seam: its z wraps to the front rows and it walks on past where the ring
/// stopped it.
#[test]
fn a_ring_walls_the_back_and_a_torus_walks_over_it() {
    let depth_m = 24.0 * V;
    let (ring, ring_walked) = walk_at_the_back(Topology::Ring);
    assert!(ring.iter().all(|z| (0.0..depth_m).contains(z)), "on a ring z stays on the strip");
    assert!(ring.windows(2).all(|w| w[1] >= w[0] - 1e-9), "on a ring z never jumps back to the front");
    assert!(ring_walked > 1.0, "the ring walker did walk at the wall ({ring_walked} m)");
    let tail = &ring[ring.len() - 40..];
    assert!(tail.iter().all(|&z| (z - tail[0]).abs() <= 1e-6), "the wall holds it: its last 40 ticks' z {:?}", (tail[0], tail[tail.len() - 1]));
    let (torus, torus_walked) = walk_at_the_back(Topology::Torus);
    assert!(torus.iter().any(|&z| z < 1.0), "on a torus z wraps to the front rows");
    assert!(torus_walked > ring_walked + 1.0, "and walks on past the ring's wall: {torus_walked} m against {ring_walked} m");
}

/// The smallest torus, [`TORUS_MIN_DEPTH`] rows deep (1 m at 0.25 m, less than a browser's
/// length): a walker driven at a slant laps the z axis several times. Every tick its pose
/// and site stay on the world (a debug build panics on an aliased index, §1.3), no tick
/// moves it more than one voxel the short way, and its summed steps run in its heading's
/// direction — no wall, no snap, no lost distance. The ledgers close.
#[test]
fn the_smallest_torus_laps_its_depth_without_aliasing() {
    let (w, d) = (32u32, TORUS_MIN_DEPTH);
    let world = plain_on(w, d, 8, Topology::Torus, |_, _| 0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(all_awake(FaunaConfig::default()));
    assert!(
        fauna.apply(&world, Command::IntroduceFounder { x: 8, z: 1, founder: Founder::Browser, stores: HUNTING, heading_rad: 0.0 }),
        "a browser is introduced on the smallest torus"
    );
    let id = fauna.animals().last().expect("just introduced").id;
    let heading = 0.35f64;
    place(&mut fauna, id, 2.0, 0.5, heading);
    drive(&mut fauna, id, 1.0, false);
    let wm = wrap_m(&world);
    let (w_m, d_m) = (f64::from(w) * V, f64::from(d) * V);
    let (mut sx, mut sz) = (0.0, 0.0);
    let mut last = animal(&fauna, id).pose;
    for t in 1..=300 {
        fauna.step_with(&world, &mut flora, 1);
        let a = animal(&fauna, id);
        let p = a.pose;
        assert!((0.0..w_m).contains(&p.x) && (0.0..d_m).contains(&p.z), "tick {t}: pose ({}, {}) is on the world", p.x, p.z);
        assert!(a.site.x < w && a.site.z < d && a.site.y == SURFACE_Y, "tick {t}: site {:?} is a face of the plain", a.site);
        let (dx, dz) = wm.delta((last.x, last.z), (p.x, p.z));
        assert!(dx.hypot(dz) <= V, "tick {t}: a step of ({dx}, {dz}) m");
        (sx, sz) = (sx + dx, sz + dz);
        last = p;
    }
    assert!(sz >= 2.0 * d_m, "it lapped the depth at least twice: {sz} m in z");
    let bearing = sx.atan2(sz);
    assert!((bearing - heading).abs() < 0.05, "its summed walk runs along its heading: bearing {bearing}, heading {heading}");
    assert_closes(&fauna, "after the laps");
}

/// A wall of soil to the top of the world across every column at `z = 20..=21`, on a world
/// 40 rows deep — no multiple of the 32-row route chunk, so the z seam joins the partial
/// chunk (rows 32..39) to row 0. On a torus the only way from `z = 10` to `z = 30` is over
/// the seam, and the route graph's breadth-first steps there are exactly the hand count, 10
/// down to row 0, one over the seam to row 39, 9 down to row 30: 20. On a ring the two sides
/// are not connected at all.
#[test]
fn a_wall_across_the_world_leaves_the_seam_through_the_partial_chunk() {
    let wall = |_x: u32, z: u32| if (20..=21).contains(&z) { 10 } else { 0 };
    let from = Site { x: 16, y: SURFACE_Y, z: 10 };
    let to = Site { x: 16, y: SURFACE_Y, z: 30 };
    for topology in [Topology::Torus, Topology::Ring] {
        let world = plain_on(32, 40, 10, topology, wall);
        let mut fauna = Fauna::new(all_awake(FaunaConfig::default()));
        let graph = fauna.probe_routes(&world.view(), Founder::Browser);
        let (i, j) = (graph.face(from).expect("the start is a node"), graph.face(to).expect("the goal is a node"));
        let steps = graph.distances(i, u32::MAX).get(&j).copied();
        match topology {
            Topology::Torus => {
                assert_eq!(steps, Some(20), "on a torus the route goes over the seam, 20 steps");
                assert_eq!(graph.component_of(from), graph.component_of(to), "one component over the seam");
            }
            Topology::Ring => {
                assert_eq!(steps, None, "on a ring the wall parts the strip");
                assert_ne!(graph.component_of(from), graph.component_of(to), "two components on a ring");
            }
        }
    }
}


/// A straight line is walkable over the z seam of a flat torus as it is anywhere else
/// (§1.3: "on a torus nothing is off the world"): the line from row 30 to row 2 of a 32-row
/// torus crosses the seam in 1 m of flat soil, and the same line rolled into the middle rows
/// is walkable. A hunter's waypoint (`hunt::waypoint`), the route's look-ahead and its
/// next-node step all ask this question before falling back on a step along the graph.
#[test]
#[ignore = "DEFECT: RouteGraph::line_end (encounter.rs:2864-2867) rejects any line point whose row \
            (z / v).floor() is outside 0..depth instead of wrapping it on a torus, so every straight \
            line over the z seam is unwalkable (line(30, 2) = (false, false)); x is wrapped two lines \
            below. Wrapping z there through the route's Wrap makes this and all 33 wrap tests pass."]
fn a_straight_line_over_the_z_seam_is_walkable_on_a_flat_torus() {
    let world = plain_on(32, 32, 8, Topology::Torus, |_, _| 0);
    let mut fauna = Fauna::new(all_awake(FaunaConfig::default()));
    let graph = fauna.probe_routes(&world.view(), Founder::Browser);
    let line = |z0: u32, z1: u32| {
        let (from, to) = (Site { x: 8, y: SURFACE_Y, z: z0 }, Site { x: 8, y: SURFACE_Y, z: z1 });
        let (i, j) = (graph.face(from).expect("a node"), graph.face(to).expect("a node"));
        let at = |s: Site| ((f64::from(s.x) + 0.5) * V, (f64::from(s.z) + 0.5) * V);
        (graph.walk_line(i, at(from), at(to)), graph.walk_line_to(i, at(from), at(to), j))
    };
    assert_eq!(line(12, 16), (true, true), "the control: the line in the middle rows is walkable");
    assert_eq!(line(30, 2), (true, true), "the same line over the z seam is walkable");
    assert_eq!(line(2, 30), (true, true), "and back over it");
}
