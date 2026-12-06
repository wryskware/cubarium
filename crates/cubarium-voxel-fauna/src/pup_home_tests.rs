//! **PUP-HOME, independent tests.** A Veilhound pup walking home keeps to water its litter
//! wades: one depth per pack (its shallowest-wading pup's), a den field over only such faces;
//! with no such way it stands. Adults route as before. Water moves without the grown body's
//! route graph changing, so the field cannot hold on the graph alone: since PATH-S5 it holds
//! while the graph's version does and every node its search judged by its water still judges
//! the same against the wade asked (`PupWater`), with no age limit (the refresh clock these
//! tests were written against is gone; `path_s5_tests` tests the key itself). The tests that
//! advance the layer's clock "past the refresh" now only start a new tick, so the next water
//! read sees the change.
//!
//! Hand-built scenes on a flat 40 × 12 floor with moats of chosen depth between a den and a
//! litter; every depth is placed relative to the lineage's own wade/drown depths, and
//! `route_refresh_s` (which now feeds only the before/after readout) is set explicitly. No
//! tuned number is asserted.

use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use std::f64::consts::FRAC_PI_2;
use std::sync::Arc;

#[path = "vh_feed_independent_tests.rs"]
mod vh_feed_independent_tests;
#[path = "bonds_eat_tests.rs"]
mod bonds_eat_tests;

const C: Founder = Founder::Chorister;
const V: f64 = 0.5;
const FLOOR: u32 = 2;
const WIDTH: u32 = 40;
const DEPTH: u32 = 12;
/// The refresh these tests run at, seconds: explicit, so no shipped cadence is relied on.
const REFRESH_S: f64 = 5.0;

fn site(x: u32, z: u32) -> Site {
    Site { x, y: FLOOR, z }
}

fn plain() -> World {
    let mut world = World::empty(VoxelConfig {
        width: WIDTH,
        height: 16,
        depth: DEPTH,
        voxel_m: V,
        seed: 901,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..WIDTH {
            for y in 1..=FLOOR {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn config() -> FaunaConfig {
    let mut config = FaunaConfig::default();
    config.founding.clearance_margin_m = 0.0;
    (config.route_clearance_m, config.route_line_clearance_m) = (0.0, 0.0);
    let phys = &mut config.founders[C.index()];
    phys.active = Activity::Always;
    phys.core.reserve_cap = 10.0;
    phys.core.maintenance_per_s = 0.001;
    phys.motor_respiration_per_s = 0.001;
    let pack = phys.pack.as_mut().expect("pack lineage");
    pack.pack_size = 1;
    pack.den_search_m = 12.0;
    pack.den_cover_m = 3.0;
    pack.den_radius_m = 0.5;
    pack.rest_radius_m = 0.25;
    pack.home_reserve_share = 1.0;
    pack.route_refresh_s = REFRESH_S;
    config
}

/// One more pack of one adult with its den on `den`, in `fauna`.
fn found_in(fauna: &mut Fauna, world: &World, den: Site) -> u64 {
    let pack = fauna.found_group(world, den, C, StartingStores::FULL, FRAC_PI_2, 1).first().copied().expect("one adult");
    let teachers = fauna.config.teachers;
    for a in fauna.animals().to_vec() {
        if crate::test_social::hound(&a) {
            fauna.controllers.set(a.id, crate::controller::heuristic(C, teachers));
        }
    }
    pack
}

fn found(world: &World, den: Site) -> (Fauna, u64) {
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    let pack = found_in(&mut fauna, world, den);
    (fauna, pack)
}

/// A litter of `n` for `pack`, each pup under the lineage's heuristic (a test fauna has no
/// controller factories).
fn whelp(fauna: &mut Fauna, world: &World, pack: u64, n: u32) -> Result<Vec<u64>, String> {
    let pups = fauna.whelp(&world.view(), pack, n)?;
    let teachers = fauna.config.teachers;
    for &p in &pups {
        fauna.controllers.set(p, crate::controller::heuristic(C, teachers));
    }
    Ok(pups)
}

/// Move body `id` onto the centre of `s`, standing.
fn put(fauna: &mut Fauna, id: u64, s: Site) {
    let mut a = fauna.body_mut(id);
    a.site = s;
    (a.pose.x, a.pose.z) = crate::pack::centre(s, V);
    a.pose.y_m = crate::surface_m(s.y, V);
}

fn body(fauna: &Fauna, id: u64) -> crate::Animal {
    *fauna.animals().iter().find(|a| a.id == id).expect("a body")
}

fn depth_at(world: &World, x: u32, z: u32) -> f64 {
    world.view().water_depth_m(i64::from(x), FLOOR, z)
}

/// Water exactly `depth_m` deep on columns `xs` over rows `zs` (topped up from what is there).
fn set_water(world: &mut World, xs: &[u32], zs: std::ops::Range<u32>, depth_m: f64) {
    for z in zs {
        for &x in xs {
            let add = depth_m - depth_at(world, x, z);
            if add > 0.0 {
                world.apply(WorldCommand::AddWater { x: i64::from(x), y: FLOOR + 1, z, volume_m3: add * V * V });
            }
        }
    }
}

/// Both ring crossings between x = 6 and x = 30.
const MOAT: [u32; 4] = [17, 18, 37, 38];

/// The pup's wade, the adult's wade and the pup's drown depth, metres.
fn depths(fauna: &Fauna, pup: u64) -> (f64, f64, f64) {
    let phys = *fauna.config.founder(C);
    let b = phys.body_at(body(fauna, pup).body);
    (phys.wade_depth_m(&b), phys.wade_depth_m(&phys.adult_body()), phys.drown_depth_m(&b))
}

fn refresh_ticks(fauna: &Fauna) -> u64 {
    cubarium_voxel::ticks_at_least_one(fauna.config.founder(C).pack.unwrap().route_refresh_s)
}

/// One controller period of body `id` on its way home: [`crate::pack::way_home`]'s point,
/// the body moved straight onto it. Every column under that straight leg (sampled each tenth
/// of a voxel) must hold water no deeper than `wade_m`. Returns the face it lands on.
fn step_home(world: &World, fauna: &mut Fauna, id: u64, den: Site, wade_m: f64) -> Site {
    let view = world.view();
    let phys = *fauna.config.founder(C);
    let h = phys.active_hunter().unwrap();
    let ring = f64::from(WIDTH) * V;
    let a = body(fauna, id);
    let geometry = phys.body_at(a.body);
    let ((x, z), _) = fauna.lane(|cx| crate::pack::way_home(cx, &view, C, &a, &geometry, &h, den));
    let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, x, z, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
    let n = ((dx.hypot(dz) / (0.1 * V)).ceil() as usize).max(1);
    for k in 0..=n {
        let t = k as f64 / n as f64;
        let cx = (((a.pose.x + dx * t) / V).floor() as i64).rem_euclid(i64::from(WIDTH));
        let cz = ((a.pose.z + dz * t) / V).floor() as u32;
        let d = view.water_depth_m(cx, FLOOR, cz);
        assert!(d <= wade_m, "body {id}'s way home steps into water {d} m deep at ({cx}, {cz}); its limit is {wade_m}");
    }
    let s = site(((x / V).floor() as i64).rem_euclid(i64::from(WIDTH)) as u32, (z / V).floor() as u32);
    let mut b = fauna.body_mut(id);
    b.site = s;
    (b.pose.x, b.pose.z) = (x.rem_euclid(ring), z);
    b.pose.y_m = crate::surface_m(s.y, V);
    s
}

/// [`step_home`] for up to `periods` periods or until the den; the faces stood on.
fn walk_home(world: &World, fauna: &mut Fauna, id: u64, den: Site, wade_m: f64, periods: usize) -> Vec<Site> {
    let mut stood = Vec::new();
    for _ in 0..periods {
        let s = step_home(world, fauna, id, den, wade_m);
        stood.push(s);
        if s == den {
            break;
        }
    }
    stood
}

/// A den at (6, 6), a newborn litter of `n` (all put at (30, 6)), water between a pup's wade
/// and an adult's on the moat columns over rows 3..12 (rows 0..3 dry: a way round).
fn moat_scene(n: u32) -> (World, Fauna, u64, Vec<u64>, Site, Site) {
    let mut world = plain();
    let den = site(6, 6);
    let (mut fauna, pack) = found(&world, den);
    let pups = whelp(&mut fauna, &world, pack, n).expect("the breeder pays for a litter");
    let (pup_wade, adult_wade, _) = depths(&fauna, pups[0]);
    assert!(pup_wade < adult_wade, "fixture: a newborn wades shallower than a grown body");
    set_water(&mut world, &MOAT, 3..DEPTH, 0.5 * (pup_wade + adult_wade));
    let away = site(30, 6);
    for &p in &pups {
        put(&mut fauna, p, away);
    }
    fauna.pack_routes.clear();
    (world, fauna, pack, pups, den, away)
}

/// Defect: a field kept past `route_refresh_s`. The way round floods with water an adult
/// still wades, so the grown body's graph is the very same `Arc` and only the field's own
/// refresh can see it: after the refresh the pup no longer walks through it.
#[test]
fn a_pups_stale_field_is_rebuilt_after_the_refresh_though_the_graph_is_unchanged() {
    let (mut world, mut fauna, _, pups, den, away) = moat_scene(1);
    let (wade, adult_wade, _) = depths(&fauna, pups[0]);
    // The field is built with the way round dry, and leads into it.
    let first = walk_home(&world, &mut fauna, pups[0], den, wade, 400);
    assert_eq!(first.last(), Some(&den), "fixture: home by the dry rows: ended at {:?}", first.last());
    assert!(first.iter().any(|s| s.z < 3), "fixture: the way round is rows 0..3");
    put(&mut fauna, pups[0], away);
    step_home(&world, &mut fauna, pups[0], den, wade);
    put(&mut fauna, pups[0], away);
    let before = fauna.pack_routes(&world.view(), C);
    set_water(&mut world, &MOAT, 0..3, 0.5 * (wade + adult_wade));
    fauna.tick += refresh_ticks(&fauna) + 1;
    let after = fauna.pack_routes(&world.view(), C);
    assert!(Arc::ptr_eq(&before, &after), "fixture: water an adult wades leaves its graph as it was");
    let stood = walk_home(&world, &mut fauna, pups[0], den, wade, 200);
    assert!(!stood.contains(&den), "no wading way home is left: {} periods, ended at {:?}", stood.len(), stood.last());
}

/// Defect: a pup that stands for good once cut off. Every row floods; it stands. The way
/// round drains (the world's own soaking, then the deep rows topped up again), the graph
/// unchanged; after the refresh it walks home round the moat.
#[test]
fn a_cut_off_pup_takes_the_way_that_opens_when_water_recedes() {
    let (mut world, mut fauna, _, pups, den, away) = moat_scene(1);
    let (wade, adult_wade, _) = depths(&fauna, pups[0]);
    let mid = 0.5 * (wade + adult_wade);
    set_water(&mut world, &MOAT, 0..3, mid);
    let stood = walk_home(&world, &mut fauna, pups[0], den, wade, 20);
    assert!(stood.iter().all(|&s| s == away), "cut off, it stands: {:?}", stood.iter().find(|&&s| s != away));
    let before = fauna.pack_routes(&world.view(), C);
    // Recede: let the world soak the moats away, then top the rows 3..12 up again.
    for _ in 0..400 {
        world.step();
    }
    set_water(&mut world, &MOAT, 3..DEPTH, mid);
    for z in 0..3 {
        for x in MOAT {
            assert!(depth_at(&world, x, z) <= wade, "fixture: row {z} of column {x} drained");
        }
    }
    for z in 3..DEPTH {
        for x in MOAT {
            assert!(depth_at(&world, x, z) > wade, "fixture: row {z} of column {x} still deep for a pup");
        }
    }
    fauna.tick += refresh_ticks(&fauna) + 1;
    let after = fauna.pack_routes(&world.view(), C);
    assert!(Arc::ptr_eq(&before, &after), "fixture: the adult's graph did not change");
    let home = walk_home(&world, &mut fauna, pups[0], den, wade, 400);
    assert_eq!(home.last(), Some(&den), "the opened way takes it home: ended at {:?} after {} periods", home.last(), home.len());
    assert!(home.iter().any(|s| s.z < 3), "round the moat by the drained rows");
}

/// Defect: a field kept after the den moves. Within one refresh period, the den goes across
/// the moat to (30, 6) and the pup is at (10, 6), beside the old den: it walks round to the
/// new den, rather than to the old one its first field led to.
#[test]
fn a_pups_way_home_follows_its_den_when_the_den_moves() {
    let (world, mut fauna, pack, pups, den, away) = moat_scene(1);
    let (wade, _, _) = depths(&fauna, pups[0]);
    step_home(&world, &mut fauna, pups[0], den, wade);
    let moved = away;
    put(&mut fauna, pups[0], site(10, 6));
    crate::test_social::set_den(&mut fauna, pack, Some(moved));
    crate::test_social::set_den(&mut fauna, pups[0], Some(moved));
    let stood = walk_home(&world, &mut fauna, pups[0], moved, wade, 400);
    assert_eq!(stood.last(), Some(&moved), "the pup walks to the den where it is now: ended at {:?}", stood.last());
}

/// Defect: an adult's way home changed by its pups. The only way across is water an adult
/// wades and a pup does not (rows 0..3 of x = 17, 18; everything else deeper than an adult
/// wades): with a litter in the pack, the adult's point is the one it gets with none, and
/// it walks home on it.
#[test]
fn an_adults_way_home_is_the_same_with_pups_in_its_pack() {
    let mut world = plain();
    let den = site(6, 6);
    let (mut lone, _) = found(&world, den);
    let (mut fauna, pack) = found(&world, den);
    let pups = whelp(&mut fauna, &world, pack, 2).expect("a litter");
    let (wade, adult_wade, _) = depths(&fauna, pups[0]);
    set_water(&mut world, &[17, 18], 0..3, 0.5 * (wade + adult_wade));
    set_water(&mut world, &[17, 18], 3..DEPTH, 1.5 * adult_wade);
    set_water(&mut world, &[37, 38], 0..DEPTH, 1.5 * adult_wade);
    let away = site(30, 6);
    for &p in &pups {
        put(&mut fauna, p, away);
    }
    let adult = |f: &Fauna| f.animals().iter().find(|a| crate::test_social::founded_hound(a)).unwrap().id;
    let (id, lone_id) = (adult(&fauna), adult(&lone));
    put(&mut fauna, id, away);
    put(&mut lone, lone_id, away);
    let phys = *fauna.config.founder(C);
    let h = phys.active_hunter().unwrap();
    let view = world.view();
    let a = body(&fauna, id);
    let b = body(&lone, lone_id);
    let with = fauna.lane(|cx| crate::pack::way_home(cx, &view, C, &a, &phys.body_at(a.body), &h, den));
    let without = lone.lane(|cx| crate::pack::way_home(cx, &view, C, &b, &phys.body_at(b.body), &h, den));
    assert_eq!(with, without, "pups in the pack leave an adult's way home as it was");
    let ring = f64::from(WIDTH) * V;
    let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, with.0.0, with.0.1, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
    assert!(with.1 && dx.hypot(dz) > 0.5 * V, "the adult is sent on, not stood: {with:?}");
    let stood = walk_home(&world, &mut fauna, id, den, adult_wade, 400);
    assert_eq!(stood.last(), Some(&den), "the adult wades home: ended at {:?}", stood.last());
    assert!(stood.iter().any(|s| s.z < 3), "through the only water it wades");
}

/// Defect: the litter's depth taken from its deepest-wading pup. An older pup wades the moat
/// and its newborn littermate does not: the older one too keeps to the newborn's depth and
/// goes round, though its own wade would take it straight across.
#[test]
fn a_litter_keeps_to_its_shallowest_wading_pups_depth() {
    let mut world = plain();
    let den = site(6, 6);
    let (mut fauna, pack) = found(&world, den);
    let pups = whelp(&mut fauna, &world, pack, 2).expect("a litter");
    let phys = *fauna.config.founder(C);
    let young = body(&fauna, pups[0]).body;
    let older = 0.5 * (young + phys.core.body_max);
    fauna.body_mut(pups[1]).body = older;
    let (shallow, _, _) = depths(&fauna, pups[0]);
    let (deeper, adult_wade, _) = depths(&fauna, pups[1]);
    assert!(shallow < deeper && deeper <= adult_wade, "fixture: {shallow} < {deeper} <= {adult_wade}");
    let moat = 0.5 * (shallow + deeper);
    set_water(&mut world, &MOAT, 3..DEPTH, moat);
    put(&mut fauna, pups[0], den);
    put(&mut fauna, pups[1], site(30, 6));
    fauna.pack_routes.clear();
    let stood = walk_home(&world, &mut fauna, pups[1], den, shallow, 400);
    assert_eq!(stood.last(), Some(&den), "the older pup gets home: ended at {:?}", stood.last());
    assert!(stood.iter().any(|s| s.z < 3), "round the moat, by the dry rows");
}

/// Qualitative reproducibility: two scenes built alike walk a pup home over the same faces.
#[test]
fn a_pups_way_round_is_the_same_on_a_second_run() {
    let run = || {
        let (world, mut fauna, _, pups, den, _) = moat_scene(1);
        let (wade, _, _) = depths(&fauna, pups[0]);
        walk_home(&world, &mut fauna, pups[0], den, wade, 400)
    };
    let (one, two) = (run(), run());
    assert!(one.last().is_some_and(|s| s.z == 6 && s.x == 6), "fixture: home: ended at {:?}", one.last());
    assert_eq!(one, two);
}

/// The real step loop: a scene of one pack, its breeder and a pup at the den (so the den
/// stays), another pup at (30, 6); `cut` floods the moat's rows 0..3 too.
fn stepped(cut: bool) -> (World, Flora, Fauna, u64) {
    let (mut world, mut fauna, _, pups, den, _) = moat_scene(2);
    if cut {
        let (wade, adult_wade, _) = depths(&fauna, pups[0]);
        set_water(&mut world, &MOAT, 0..3, 0.5 * (wade + adult_wade));
    }
    put(&mut fauna, pups[0], den);
    (world, Flora::new(FloraConfig::default()), fauna, pups[1])
}

/// Defect: a standing pup that turns or drifts. Stepped for its own walk of two voxels and
/// more, a cut-off pup keeps its column and heading; the same pup with the way round dry
/// does walk off (so the step does drive it home).
#[test]
fn a_cut_off_pup_stands_still_under_the_real_step() {
    let ticks = {
        let (_, _, f, _) = stepped(false);
        let m = f.config.manifest(C);
        // Long enough to walk four voxels at its cruise, and twenty controller periods.
        ((4.0 * V / m.cruise_m_per_s).max(20.0 * m.controller_period_s) / cubarium_voxel::DT).ceil() as usize
    };
    let run = |cut: bool| {
        let (world, mut flora, mut fauna, pup) = stepped(cut);
        let start = body(&fauna, pup);
        let (mut far, mut turned) = (0.0f64, 0.0f64);
        let ring = f64::from(WIDTH) * V;
        for _ in 0..ticks {
            fauna.step(&world, &mut flora);
            let Some(now) = fauna.animals().iter().find(|a| a.id == pup) else { break };
            let (dx, dz) = crate::pose::wrapped_delta(start.pose.x, start.pose.z, now.pose.x, now.pose.z, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
            far = far.max(dx.hypot(dz));
            let d = (now.pose.heading_rad - start.pose.heading_rad + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            turned = turned.max(d.abs());
        }
        (far, turned)
    };
    let (open_far, _) = run(false);
    assert!(open_far > V, "control: with a way round the pup walks off ({open_far} m)");
    let (far, turned) = run(true);
    assert!(far < 0.5 * V, "a cut-off pup keeps its column: it went {far} m");
    assert!(turned < 0.1, "and its heading: it turned {turned} rad");
}

/// Defect: a pup in water past its depth left standing in it. On a moat face an adult wades
/// but deeper than the pup drowns in, the real step's wade-out gets it to water it wades
/// before its drown clock runs out, and it lives.
#[test]
fn a_pup_in_water_it_drowns_in_wades_out_within_its_drown_clock() {
    let mut world = plain();
    let den = site(6, 6);
    let (mut fauna, pack) = found(&world, den);
    let pup = whelp(&mut fauna, &world, pack, 1).expect("a pup")[0];
    let (wade, adult_wade, drown) = depths(&fauna, pup);
    assert!(drown < adult_wade, "fixture: a pup drowns in water an adult wades ({drown} < {adult_wade})");
    let depth = 0.5 * (drown + adult_wade);
    set_water(&mut world, &[17, 18], 0..DEPTH, depth);
    put(&mut fauna, pup, site(17, 6));
    fauna.pack_routes.clear();
    let mut flora = Flora::new(FloraConfig::default());
    let clock = fauna.config.founder(C).drown_ticks();
    let mut out = None;
    for t in 0..clock {
        fauna.step(&world, &mut flora);
        let Some(a) = fauna.animals().iter().find(|a| a.id == pup) else { panic!("the pup died in the water at tick {t}") };
        if world.view().water_depth_m(i64::from(a.site.x), a.site.y, a.site.z) <= wade {
            out = Some(t);
            break;
        }
    }
    assert!(out.is_some(), "the pup is out of water it cannot wade within {clock} ticks");
    assert!(fauna.animals().iter().any(|a| a.id == pup), "and alive");
}


/// A feast inside the den radius does not license water deeper than the litter wades.
/// Exercise both tactics with a blocked crossing, a dry way round, and dry open ground.
#[test]
fn pup_feast_keeps_to_home_wading_routes() {
    use crate::controller::Actions;

    for tactics in [true] { // BONDS stage 1: the old comparison tactic is gone
        for water in ["blocked", "detour", "dry"] {
            let mut world = plain();
            let den = site(8, 6);
            let feast = site(16, 6);
            let mut cfg = config();
            cfg.hunt.carcass_scan_m = 12.0;
            let phys = &mut cfg.founders[C.index()];
            phys.cruise_body_lengths_per_s = 4.0 / phys.adult_length_m;
            phys.core.growth_max_per_s = 0.0;
            let pk = phys.pack.as_mut().unwrap();
            pk.den_radius_m = 5.0;
            pk.provision_rate_per_s = 0.0;
            let _ = tactics; // BONDS stage 1: the tactic layer is the only one
            let mut fauna = Fauna::new(cfg);
            fauna.set_births_enabled(false);
            let pack = found_in(&mut fauna, &world, den);
            let pup = whelp(&mut fauna, &world, pack, 1).expect("a pup")[0];
            put(&mut fauna, pup, den);
            let (wade, adult_wade, _) = depths(&fauna, pup);
            assert!(wade < adult_wade);
            if water != "dry" {
                let rows = if water == "blocked" { 0..DEPTH } else { 3..DEPTH };
                set_water(&mut world, &[12, 13, 37, 38], rows, 0.5 * (wade + adult_wade));
            }
            let mut flora = Flora::new(FloraConfig::default());
            let kill = lay_feast(&world, &mut fauna, pack, feast);
            let mut reached = false;
            for tick in 0..240 {
                // Keep this a hungry pup's routing test, independent of satiety tuning.
                fauna.body_mut(pup).eating = true;
                let i = fauna.animals().iter().position(|a| a.id == pup).expect("the pup lives");
                let act = fauna.lane(|cx| crate::pack::steer(cx, i, &world.view(), &flora.view(), false, 1.0, Actions::REST, None)).expect("pup tactic");
                let a = body(&fauna, pup);
                let geometry = fauna.config.founder(C).body_at(a.body);
                let cols = crate::body::mouth_columns(&world.view(), &a.pose, &geometry);
                let at_feast = mouth_on(&fauna, &world, &cols, a.site.y, kill);
                if at_feast && act.feed > 0.0 && act.forward == 0.0 {
                    reached = true;
                    break;
                }
                if water == "blocked" {
                    assert_eq!(act.forward, 0.0, "tactics={tactics}, tick={tick}: an unreachable feast leaves the pup at its den");
                }
                fauna.step(&world, &mut flora);
                let now = body(&fauna, pup);
                assert!(depth_at(&world, now.site.x, now.site.z) <= wade,
                    "tactics={tactics}, {water}, tick={tick}: the pup entered water beyond its home wade");
            }
            assert_eq!(reached, water != "blocked", "tactics={tactics}, {water}: feast arrival at {:?}", body(&fauna, pup).site);
        }
    }
}

// ---- PUP-FEAST, independent tests (written apart from the implementer's). ----
//
// A pup bound for a feast within the den radius keeps to water its litter wades, as on its
// way home; a feast it cannot reach so leaves it in its den behaviour. Same flat ring floor
// (x wraps at WIDTH, z does not); every depth is set between the pup's wade and the adult's,
// so only the pup machinery (not the grown body's routing) can keep it dry. No tuned number
// is asserted: den radius, pace and scan range are explicit test settings.

/// One pack with its den on `den`, one newborn pup stood on `pup_at`, a carcass on `feast`
/// (the pack's feast too, so both pup tactics see it), and the depth between the pup's wade
/// and the adult's. `tactics` picks the tactic layer.
fn feast_scene(tactics: bool, den: Site, pup_at: Site, feast: Site) -> (World, Flora, Fauna, u64, f64, f64) {
    let world = plain();
    let mut cfg = config();
    cfg.hunt.carcass_scan_m = 12.0;
    let phys = &mut cfg.founders[C.index()];
    phys.cruise_body_lengths_per_s = 4.0 / phys.adult_length_m;
    phys.core.growth_max_per_s = 0.0;
    let pk = phys.pack.as_mut().unwrap();
    pk.den_radius_m = 6.0;
    pk.provision_rate_per_s = 0.0;
    let _ = tactics; // BONDS stage 1: the tactic layer is the only one
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    let pack = found_in(&mut fauna, &world, den);
    let pup = whelp(&mut fauna, &world, pack, 1).expect("a pup")[0];
    put(&mut fauna, pup, pup_at);
    let (wade, adult_wade, _) = depths(&fauna, pup);
    assert!(wade < adult_wade, "fixture: a newborn wades shallower than a grown body");
    lay_feast(&world, &mut fauna, pack, feast);
    let flora = Flora::new(FloraConfig::default());
    (world, flora, fauna, pup, wade, 0.5 * (wade + adult_wade))
}

/// REMAINS: a dead frondgrazer holding 10 organic units lying on `feast`, made pack `pack`'s
/// feast: its remains id.
fn lay_feast(world: &World, fauna: &mut Fauna, pack: u64, feast: Site) -> u64 {
    let kill = fauna.lay_remains(feast, Founder::Browser, 10.0, 0.0, world.config().voxel_m).expect("a body is laid");
    let _ = pack;
    for id in crate::test_social::grown_hounds(fauna) {
        fauna.side_mut(|s| { s.hounds.entry(id).or_default().feast = Some(kill); });
    }
    kill
}

/// Whether a mouth on `cols` standing at layer `y` reaches dead body `kill`.
fn mouth_on(fauna: &Fauna, world: &World, cols: &[(i64, u32)], y: u32, kill: u64) -> bool {
    fauna.view().remains.iter().any(|r| r.id == kill && crate::body::mouth_reaches(r, i64::from(world.config().width), cols, y))
}

/// What a hungry pup did over up to `ticks` real steps: whether it fed at `feast`, the
/// faces it stood on, and the largest `forward` it was given. Every step asserts the pup
/// never stands in water deeper than `wade` and that the feast is still there to go to.
struct Walk {
    fed: bool,
    stood: Vec<Site>,
    max_forward: f64,
}

fn walk_to_feast(world: &mut World, flora: &mut Flora, fauna: &mut Fauna, pup: u64, feast: Site, wade: f64, ticks: usize, what: &str) -> Walk {
    use crate::controller::Actions;
    fauna.pack_routes.clear();
    let mut walk = Walk { fed: false, stood: Vec::new(), max_forward: 0.0 };
    let kill = fauna.view().remains.iter().find(|r| r.site == feast).expect("the feast's body").id;
    for tick in 0..ticks {
        let left = fauna.view().remains.iter().any(|r| r.id == kill && r.edible());
        assert!(left, "{what}, tick {tick}: fixture: the feast is still there");
        fauna.body_mut(pup).eating = true;
        let i = fauna.animals().iter().position(|a| a.id == pup).expect("the pup lives");
        let act = fauna.lane(|cx| crate::pack::steer(cx, i, &world.view(), &flora.view(), false, 1.0, Actions::REST, None)).expect("pup tactic");
        walk.max_forward = walk.max_forward.max(act.forward);
        let a = body(fauna, pup);
        let geometry = fauna.config.founder(C).body_at(a.body);
        let cols = crate::body::mouth_columns(&world.view(), &a.pose, &geometry);
        let at = mouth_on(fauna, world, &cols, a.site.y, kill);
        if at && act.feed > 0.0 && act.forward == 0.0 {
            walk.fed = true;
            break;
        }
        fauna.step(world, flora);
        let now = body(fauna, pup);
        walk.stood.push(now.site);
        let d = depth_at(world, now.site.x, now.site.z);
        assert!(d <= wade, "{what}, tick {tick}: the pup stands in water {d} m deep at {:?}; its wade is {wade}", now.site);
    }
    walk
}

/// Defect: an unreachable feast that freezes the pup where it is (or sends it into the
/// water anyway) instead of leaving it to its den behaviour. The pup stands 3.5 m from its
/// den (past half the den radius, so its den behaviour is to walk home); the feast, 5 m from
/// the den, is cut off both ways round the ring by water the pup cannot wade; the way home
/// is dry. It walks home and never feeds.
#[test]
fn a_pup_cut_off_from_its_feast_walks_home_instead() {
    for tactics in [true] { // BONDS stage 1: the old comparison tactic is gone
        let what = format!("tactics={tactics}");
        let (den, pup_at, feast) = (site(8, 6), site(15, 6), site(18, 6));
        let (mut world, mut flora, mut fauna, pup, wade, deep) = feast_scene(tactics, den, pup_at, feast);
        // Between the pup and the feast, and on the far side of the ring (between the den
        // and the feast the long way round): the feast lies on a strip the pup cannot reach.
        set_water(&mut world, &[16, 17, 30, 31], 0..DEPTH, deep);
        let half = 0.5 * fauna.config.founder(C).pack.unwrap().den_radius_m;
        let away = |s: Site| {
            let (dx, dz) = crate::pose::wrapped_delta(f64::from(den.x) * V, f64::from(den.z) * V, f64::from(s.x) * V, f64::from(s.z) * V, cubarium_voxel::WrapM::ring(f64::from(WIDTH) * V, f64::INFINITY));
            dx.hypot(dz)
        };
        assert!(away(pup_at) > half, "fixture: the pup starts beyond half the den radius");
        let walk = walk_to_feast(&mut world, &mut flora, &mut fauna, pup, feast, wade, 240, &what);
        assert!(!walk.fed, "{what}: the pup fed at a feast it cannot reach");
        let home = walk.stood.iter().position(|&s| away(s) <= half);
        assert!(home.is_some(), "{what}: the pup never came within half the den radius; it stood on {:?}", walk.stood.last());
    }
}

/// Defect: the feast's own face left unchecked (the wading field admits its goal whatever
/// its water). A feast lying alone in water deeper than the pup wades, with dry ground right
/// up to it (so the field's dry faces would lead in): the pup never stands in that water,
/// and at its den it does not set off for the feast (its den behaviour there is to stand).
#[test]
fn a_pup_does_not_set_off_for_a_feast_lying_in_deep_water() {
    for tactics in [true] { // BONDS stage 1: the old comparison tactic is gone
        let what = format!("tactics={tactics}");
        let (den, feast) = (site(8, 6), site(16, 6));
        let (mut world, mut flora, mut fauna, pup, wade, deep) = feast_scene(tactics, den, den, feast);
        set_water(&mut world, &[feast.x], feast.z..feast.z + 1, deep);
        assert!(depth_at(&world, feast.x, feast.z) > wade, "fixture: the feast's face is too deep for the pup");
        let walk = walk_to_feast(&mut world, &mut flora, &mut fauna, pup, feast, wade, 120, &what);
        assert!(!walk.fed, "{what}: the pup fed at a feast in water it cannot wade");
        assert_eq!(walk.max_forward, 0.0, "{what}: the pup at its den was sent toward a feast it cannot reach");
    }
}

/// Defect: a route that breaks across the ring's seam (an unwrapped delta, a straight leg
/// judged without the wrap). Den at x = 2, feast at x = 37 (2.5 m apart across the seam);
/// water the pup cannot wade fills the seam columns except the rows 0..3 way round, and a
/// full-width wall of it at x = 20 shuts the long way round the ring. The pup reaches the
/// feast, dry, by the seam detour.
#[test]
fn a_pup_reaches_a_feast_across_the_ring_seam_by_a_dry_detour() {
    for tactics in [true] { // BONDS stage 1: the old comparison tactic is gone
        let what = format!("tactics={tactics}");
        let (den, feast) = (site(2, 6), site(37, 6));
        let (mut world, mut flora, mut fauna, pup, wade, deep) = feast_scene(tactics, den, den, feast);
        set_water(&mut world, &[39, 0], 3..DEPTH, deep);
        set_water(&mut world, &[20], 0..DEPTH, deep);
        let walk = walk_to_feast(&mut world, &mut flora, &mut fauna, pup, feast, wade, 360, &what);
        assert!(walk.fed, "{what}: the pup never reached the feast; it stood on {:?}", walk.stood.last());
        assert!(walk.stood.iter().any(|s| s.z < 3), "{what}: fixture: it went by the dry rows round the seam water");
        assert!(walk.stood.iter().all(|s| s.x <= 4 || s.x >= 35), "{what}: the pup wandered the long way round the ring: {:?}", walk.stood);
    }
}

// VH-FEED: explicit 4 m nursery, 10 m feast range, kill 8 m from the den.
fn vh_feed_scene(feast_x: u32, escort: bool) -> (World, Flora, Fauna, u64, Site) {
    let den = site(3, 6);
    let feast = site(feast_x, 6);
    let (world, flora, mut fauna, pup, _, _) = feast_scene(true, den, den, feast);
    let pk = Arc::make_mut(&mut fauna.config).founders[C.index()].pack.as_mut().unwrap();
    pk.den_radius_m = 4.0;
    pk.pup_feast_m = 10.0;
    let adult = fauna.animals().iter().find(|a| crate::test_social::founded_hound(a)).unwrap().id;
    put(&mut fauna, adult, if escort { feast } else { den });
    fauna.body_mut(adult).founder_state.held = crate::controller::Actions { forward: 0.0, turn: 0.0, feed: 1.0 };
    let b = body(&fauna, adult);
    // Explicit sight input: the fixture tests the feeding rule, not the sense pass.
    let tick = fauna.tick;
    fauna.side_mut(|side| {
        let percept = side.percepts.entry(pup).or_default();
        percept.n = 1;
        percept.tracks[0] = crate::perception::Track {
            known: true, id: adult, modes: crate::perception::SIGHT, tick,
            x: b.pose.x, z: b.pose.z, ..Default::default()
        };
    });
    fauna.body_mut(pup).eating = true;
    (world, flora, fauna, pup, feast)
}

fn vh_feed_act(world: &World, flora: &Flora, fauna: &mut Fauna, pup: u64) -> crate::controller::Actions {
    let i = fauna.animals().iter().position(|a| a.id == pup).unwrap();
    fauna.lane(|cx| crate::pack::steer(cx, i, &world.view(), &flora.view(), false, 1.0, crate::controller::Actions::REST, None)).unwrap()
}

#[test]
fn vh_feed_hungry_pup_follows_feeding_adult_eight_metres_out() {
    let (world, flora, mut fauna, pup, feast) = vh_feed_scene(19, true);
    Arc::make_mut(&mut fauna.config).hunt.carcass_scan_m = 1.0;
    let act = vh_feed_act(&world, &flora, &mut fauna, pup);
    assert!(act.forward > 0.0 && act.feed > 0.0, "walk to the escorted kill");
    put(&mut fauna, pup, feast);
    let act = vh_feed_act(&world, &flora, &mut fauna, pup);
    assert_eq!(act.forward, 0.0);
    assert!(act.feed > 0.0, "eat on arrival");
}

#[test]
fn vh_feed_no_grown_member_at_kill_stays_home() {
    let (world, flora, mut fauna, pup, _) = vh_feed_scene(19, false);
    assert_eq!(vh_feed_act(&world, &flora, &mut fauna, pup).forward, 0.0);
}

#[test]
fn vh_feed_beyond_feast_range_stays_home() {
    let (world, flora, mut fauna, pup, _) = vh_feed_scene(19, true);
    Arc::make_mut(&mut fauna.config).founders[C.index()].pack.as_mut().unwrap().pup_feast_m = 7.0;
    assert_eq!(vh_feed_act(&world, &flora, &mut fauna, pup).forward, 0.0);
}

#[test]
fn vh_feed_sated_pup_walks_home() {
    let (world, flora, mut fauna, pup, feast) = vh_feed_scene(19, true);
    put(&mut fauna, pup, feast);
    fauna.body_mut(pup).eating = false;
    // Face the den: the first action can then walk rather than turn in place.
    fauna.body_mut(pup).pose.heading_rad = -FRAC_PI_2;
    let act = vh_feed_act(&world, &flora, &mut fauna, pup);
    assert!(act.forward > 0.0);
    assert_eq!(act.feed, 0.0);
}

#[test]
fn vh_feed_den_radius_still_needs_no_escort() {
    let (world, flora, mut fauna, pup, _) = vh_feed_scene(9, false);
    Arc::make_mut(&mut fauna.config).founders[C.index()].pack.as_mut().unwrap().pup_feast_m = 0.0;
    assert!(vh_feed_act(&world, &flora, &mut fauna, pup).forward > 0.0);
}
