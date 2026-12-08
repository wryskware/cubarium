//! WATER-FIELDS (M5) independent tests. Wrysk, 2026-11-02, "use (1) for the snails": a
//! thirsty ripple-snail heads for the standing water it can reach soonest by walking, not
//! the straight-line nearest, and roam's wet-land fallback does the same
//! (design/fauna-shared-maps-plan-2026-10-31.md, M5 and stage 5).
//!
//! Expectations are hand-worked on small worlds: route steps go one column to a
//! face-neighbouring column, so on a flat floor a walk is the (wrapped) Manhattan distance and
//! around a wall it is the detour counted by hand. Every knob a case depends on is set here;
//! tuned defaults are only read (the film and water clocks).
use super::*;
use crate::reflex_test_support::{flat, plants, seed_land_film};
use crate::{Command, Fauna, FaunaConfig, StartingStores};
use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};
use cubarium_voxel_flora::{Flora, Site};

const V: f64 = 0.25;
const SNAIL: Founder = Founder::RippleSnail;
/// The snail's start column on the 25 × 25 floor (faces at y = 2).
const START: (u32, u32) = (12, 12);

fn set(w: &mut World, x: u32, y: u32, z: u32, material: Material) {
    w.apply(Edit::SetMaterial { x: i64::from(x), y, z, material });
}

fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn flood(w: &mut World, s: Site) {
    let cell = w.config().voxel_volume();
    w.apply(Edit::AddWater { x: i64::from(s.x), y: s.y + 1, z: s.z, volume_m3: cell });
    assert!(w.view().standing_depth_m(i64::from(s.x), s.y, s.z) > 0.0, "fixture: water stands on {s:?}");
}

fn drain(w: &mut World, s: Site) {
    let cell = w.config().voxel_volume();
    w.apply(Edit::RemoveWater { x: i64::from(s.x), y: s.y + 1, z: s.z, volume_m3: cell });
    assert_eq!(w.view().standing_depth_m(i64::from(s.x), s.y, s.z), 0.0, "fixture: {s:?} drained");
}

/// Pore fill `p` in the soil voxel under face `s` (free water put in as air and turned back
/// to soil keeps as pore water; the method of `snail_land_tests::set_pore`).
fn moisten(w: &mut World, s: Site, p: f64) {
    let cap = w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    set(w, s.x, s.y, s.z, Material::Air);
    w.apply(Edit::AddWater { x: i64::from(s.x), y: s.y, z: s.z, volume_m3: p * cap });
    set(w, s.x, s.y, s.z, Material::Soil);
}

/// The ridge: a rock wall one voxel thick at z = 14 over x = 6..=18, six voxels tall (no
/// step over it, no climbing). From START (12, 12):
/// - NEAR (12, 15) is 0.75 m away in a line but 17 steps by foot: 7 along to a wall end,
///   3 across, 7 back (around the torus in z it is 12 + 10 = 22);
/// - FAR (12, 7) is 1.25 m away in a line and 5 steps by foot.
const NEAR: Site = Site { x: 12, y: 2, z: 15 };
const FAR: Site = Site { x: 12, y: 2, z: 7 };
const NEAR_STEPS: u32 = 17;
const FAR_STEPS: u32 = 5;

fn ridge() -> World {
    let mut w = flat(Topology::Torus);
    for x in 6..=18 {
        for y in 3..=8 {
            set(&mut w, x, y, 14, Material::Rock);
        }
    }
    w
}

/// A walking snail lineage with every knob these cases read set here: margin 0 (water facts
/// exactly on the flooded faces), one-voxel steps, no wall climbing, always awake.
fn config(water_search_m: f64, roam_search_m: f64, detour: f64, fields: bool) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.maps.water_fields = fields;
    c.teachers.route_detour = detour;
    let p = &mut c.founders[SNAIL.index()];
    p.water_margin_m = 0.0;
    p.step_up_m = V;
    p.step_down_m = V;
    p.climbs_walls = false;
    p.active = crate::Activity::Always;
    let am = p.amphibious.as_mut().expect("the ripple-snail is amphibious");
    am.on_land = true;
    am.water_search_m = water_search_m;
    am.roam_search_m = roam_search_m;
    am.step_moisture_min = 0.0;
    c
}

fn introduce(w: &World, c: FaunaConfig, at: (u32, u32), ashore: bool) -> Fauna {
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    assert!(f.apply(w, Command::IntroduceFounder {
        x: i64::from(at.0), z: at.1, founder: SNAIL, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    let id = f.animals()[0].id;
    let mut a = f.body_mut(id);
    a.mobility.ashore = ashore;
    a.mobility.thirsty = false;
    a.mobility.retract_ticks = 0;
    a.mobility.mode = crate::MobilityMode::Ground;
    a.state = State::Resting;
    a.eating = false;
    drop(a);
    f
}

/// The frozen point before the controllers: the shared maps for every lineage due.
fn warm(f: &mut Fauna, w: &World, flora: &Flora) {
    crate::maps::warm(f.core_mut(), &w.view(), &flora.view(), &[true; Founder::COUNT]);
}

fn night() -> Sky {
    Sky { downpour: false, rain_m_per_s: 0.0, clock_on: false, daylight: 0.0, life_daylight: 0.0 }
}

/// The walk key the water reflex's walk takes (`None`: no thirst walk at all).
fn thirst_goal(f: &mut Fauna, w: &World, flora: &Flora) -> Option<Option<u64>> {
    let (view, fv) = (w.view(), flora.view());
    f.lane(|f| to_water(f, 0, &view, &fv)).map(|(_, k)| k)
}

fn roam_goal(f: &mut Fauna, w: &World, flora: &Flora) -> Option<(crate::controller::Actions, Option<u64>)> {
    let (view, fv) = (w.view(), flora.view());
    f.lane(|f| roam_reflex(f, 0, &view, &fv, &night(), crate::controller::Actions::default()))
}

fn key(s: Site) -> Option<u64> {
    Some(FaunaCore::walk_key_face(s))
}

/// The hand-counted walks are the graph's own (a guard on the fixture, not the change).
fn check_ridge_walks(f: &mut Fauna, w: &World) {
    let g = f.probe_routes(&w.view(), SNAIL);
    let from = g.face(face(START.0, START.1)).expect("start is a node");
    let d = g.distances(from, 100);
    assert_eq!(d.get(&g.face(NEAR).expect("NEAR is a node")), Some(&NEAR_STEPS), "fixture: NEAR walk");
    assert_eq!(d.get(&g.face(FAR).expect("FAR is a node")), Some(&FAR_STEPS), "fixture: FAR walk");
}

/// **Across a ridge, thirst and the wet-bank fallback pick the walk-nearest.** The bound
/// (detour 3 × 1.5 m = 18 steps) admits both targets, so this is a choice between them,
/// not truncation. The fields-off arm shows the fixture separates the two rules.
#[test]
fn water_fields_indep_ridge_thirst_and_wet_bank_choose_the_walk_nearest() {
    let flora = plants();
    // Thirst: both faces hold standing water; the snail is ashore at START.
    let mut w = ridge();
    flood(&mut w, NEAR);
    flood(&mut w, FAR);
    let mut old = introduce(&w, config(1.5, 1.5, 3.0, false), START, true);
    check_ridge_walks(&mut old, &w);
    assert_eq!(thirst_goal(&mut old, &w, &flora), Some(key(NEAR)), "fixture: the line-nearest rule takes NEAR");
    let mut new = introduce(&w, config(1.5, 1.5, 3.0, true), START, true);
    warm(&mut new, &w, &flora);
    assert_eq!(thirst_goal(&mut new, &w, &flora), Some(key(FAR)), "thirst walks to the pond it reaches soonest");

    // Wet bank: the two faces are moist land, nothing else is; the snail swims at START.
    let mut w = ridge();
    for s in [NEAR, FAR] {
        moisten(&mut w, s, 0.9);
    }
    flood(&mut w, face(START.0, START.1));
    let banks = |fields| {
        let mut c = config(1.5, 1.5, 3.0, fields);
        c.founders[SNAIL.index()].amphibious.as_mut().unwrap().step_moisture_min = 0.5;
        c
    };
    let mut old = introduce(&w, banks(false), START, false);
    assert_eq!(roam_goal(&mut old, &w, &flora).map(|g| g.1), Some(key(NEAR)), "fixture: the line-nearest bank is NEAR");
    let mut new = introduce(&w, banks(true), START, false);
    warm(&mut new, &w, &flora);
    assert_eq!(roam_goal(&mut new, &w, &flora).map(|g| g.1), Some(key(FAR)), "a swimmer heads for the bank it reaches soonest");
}

/// **A thirsty snail's first steps go toward the pond it can walk to.** The full step, with
/// the heuristic controller: thirst set from the drying clock between its return lines and
/// death. FAR lies south (−z); the way to NEAR starts along x toward a wall end.
#[test]
fn water_fields_indep_thirsty_snail_first_steps_head_for_the_walkable_pond() {
    let mut w = ridge();
    flood(&mut w, NEAR);
    flood(&mut w, FAR);
    let run = |fields: bool| {
        let mut c = config(1.5, 1.5, 3.0, fields);
        c.founders[SNAIL.index()].cruise_body_lengths_per_s = 3.0;
        let am = c.founders[SNAIL.index()].amphibious.unwrap();
        let mut flora = plants();
        let mut f = introduce(&w, c, START, true);
        let id = f.animals()[0].id;
        let teachers = f.config().teachers;
        assert!(f.set_controller(id, crate::controller::heuristic(SNAIL, teachers)));
        f.body_mut(id).mobility.dryness =
            0.5 * (am.return_fraction.max(am.day_return_fraction) + am.lethal_fraction);
        let start = f.view().animal(id).map(|a| (a.pose.x, a.pose.z)).unwrap();
        let mut thirsty = 0;
        for _ in 0..40 {
            f.step(&w, &mut flora);
            thirsty += usize::from(f.view().animal(id).expect("alive").mobility.thirsty);
        }
        assert!(thirsty > 30, "fixture: the snail stays thirsty ({thirsty} of 40 ticks)");
        let a = f.view().animal(id).copied().unwrap();
        w.config().wrap_m().delta(start, (a.pose.x, a.pose.z))
    };
    let (ox, oz) = run(false);
    assert!(!(oz < -V), "fixture: the line-nearest rule does not head south ({ox:.3}, {oz:.3})");
    let (dx, dz) = run(true);
    assert!(dz < -V && dx.abs() < -dz, "heads south toward FAR: moved ({dx:.3}, {dz:.3}) m");
}

/// **Nothing beyond `route_detour × reach` steps is chosen**, for either field, each with
/// its own reach (water 1.0 m and roam 2.0 m at detour 1: 4 and 8 steps). Water five
/// steps off, 0.90 m in a line (inside the water reach), gives no thirst walk; water
/// exactly four steps off is taken. A wet bank six steps off is in the roam reach (beyond
/// the water reach); one nine steps off is not.
#[test]
fn water_fields_indep_targets_past_detour_times_reach_are_not_chosen() {
    let flora = plants();
    let c = config(1.0, 2.0, 1.0, true);
    // Water: (14, 15) is 2 + 3 = 5 steps; (12, 16) is 4 steps.
    for (pond, steps, want) in [(face(14, 15), 5, None), (face(12, 16), 4, Some(key(face(12, 16))))] {
        let mut w = flat(Topology::Torus);
        flood(&mut w, pond);
        let mut f = introduce(&w, c.clone(), START, true);
        let g = f.probe_routes(&w.view(), SNAIL);
        let from = g.face(face(START.0, START.1)).unwrap();
        assert_eq!(g.distances(from, 100).get(&g.face(pond).unwrap()), Some(&steps), "fixture walk");
        warm(&mut f, &w, &flora);
        assert_eq!(thirst_goal(&mut f, &w, &flora), want, "pond {pond:?} at {steps} steps, bound 4");
    }
    // Wet land: moist (12, 18) is 6 steps; moist (12, 21) is 9 steps (12 → 21 by z; the
    // other way round the torus is 16).
    for (bank, want) in [(face(12, 18), Some(key(face(12, 18)))), (face(12, 21), None)] {
        let mut w = flat(Topology::Torus);
        moisten(&mut w, bank, 0.9);
        flood(&mut w, face(START.0, START.1));
        let mut cb = c.clone();
        cb.founders[SNAIL.index()].amphibious.as_mut().unwrap().step_moisture_min = 0.5;
        let mut f = introduce(&w, cb, START, false);
        warm(&mut f, &w, &flora);
        assert_eq!(roam_goal(&mut f, &w, &flora).map(|g| g.1), want, "bank {bank:?}, bound 8");
    }
}

/// **Water appearing or vanishing changes the choice within one second**, even when M3's
/// own water timer is longer (5 s here). FAR_POND is six steps off; NEW_POND, two steps,
/// floods after the first read and drains again later.
#[test]
fn water_fields_indep_choice_follows_water_appearing_and_vanishing_within_one_second() {
    let flora = plants();
    let far = face(12, 18);
    let near = face(12, 14);
    let mut w = flat(Topology::Torus);
    flood(&mut w, far);
    let mut c = config(1.5, 1.5, 3.0, true);
    c.teachers.route_water_every_s = 5.0;
    let mut f = introduce(&w, c, START, true);
    let second = cubarium_voxel::ticks_at_least_one(1.0);
    let at = |f: &mut Fauna, w: &World, tick: u64| {
        f.probe_set_tick(tick);
        warm(f, w, &flora);
        thirst_goal(f, w, &flora)
    };
    assert_eq!(at(&mut f, &w, 0), Some(key(far)), "fixture: the only pond");
    flood(&mut w, near);
    // The flood happened after tick 0's read: by one second later the choice is the new pond.
    let mut seen = Vec::new();
    for tick in 1..=second {
        seen.push(at(&mut f, &w, tick));
    }
    assert_eq!(seen.last().unwrap(), &Some(key(near)), "appeared: chosen within {second} ticks");
    let t0 = second + 1;
    assert_eq!(at(&mut f, &w, t0), Some(key(near)));
    drain(&mut w, near);
    let mut seen = Vec::new();
    for tick in t0 + 1..=t0 + second {
        seen.push(at(&mut f, &w, tick));
    }
    assert_eq!(seen.last().unwrap(), &Some(key(far)), "vanished: dropped within {second} ticks");
}

/// **Film facts refresh on their own timer** (`fauna.maps.water_film_every_s`, read from the
/// config): film seeded on land with no plant step at all is a roam target by that period,
/// with the plant clock on or off.
#[test]
fn water_fields_indep_film_refreshes_on_its_own_timer_without_a_plant_step() {
    for plant_clock in [false, true] {
        let mut w = flat(Topology::Torus);
        let mut flora = plants();
        let mut c = config(1.5, 1.0, 3.0, true);
        c.maps.plant_clock = plant_clock;
        let film_ticks = cubarium_voxel::ticks_at_least_one(c.maps.water_film_every_s);
        let mut f = introduce(&w, c, START, true);
        f.probe_set_tick(0);
        warm(&mut f, &w, &flora);
        assert_eq!(roam_goal(&mut f, &w, &flora), None, "fixture: no film, ashore: no roam");
        seed_land_film(&mut w, &mut flora);
        let mut last = None;
        for tick in 1..=film_ticks {
            f.probe_set_tick(tick);
            warm(&mut f, &w, &flora);
            last = roam_goal(&mut f, &w, &flora);
        }
        let goal = last.and_then(|g| g.1);
        assert!(goal.is_some(), "plant_clock {plant_clock}: film is a target by {film_ticks} ticks");
    }
}

/// **Roam's film choice is the local scan's where the facts are current** (plan §3: exact),
/// including film at a wall's foot and beside a stacked slab, and across the torus seam.
/// Film is left only on faces touching the wall and the slab; every other face is grazed
/// bare.
#[test]
fn water_fields_indep_roam_film_choice_unchanged_beside_walls_slabs_and_seams() {
    let mut w = flat(Topology::Torus);
    // A wall at x = 15 over z = 10..=14 and the same across the seam at x = 1, z = 0..=2, 22..=24.
    for z in 10..=14 {
        for y in 3..=8 {
            set(&mut w, 15, y, z, Material::Rock);
        }
    }
    for z in [22, 23, 24, 0, 1, 2] {
        for y in 3..=8 {
            set(&mut w, 1, y, z, Material::Rock);
        }
    }
    // A slab two voxels over the floor at (10..=11, 12): its top is a second standing face.
    for x in 10..=11 {
        set(&mut w, x, 5, 12, Material::Rock);
    }
    let mut flora = plants();
    seed_land_film(&mut w, &mut flora);
    let keep = |s: Site| (s.x == 14 && (10..=14).contains(&s.z))
        || (s.x == 2 && [22, 23, 24, 0, 1, 2].contains(&s.z))
        || (s.y == 2 && s.z == 12 && (10..=11).contains(&s.x));
    let sites: Vec<Site> = (0..25)
        .flat_map(|x| (0..25).map(move |z| (x, z)))
        .flat_map(|(x, z)| (0..12).map(move |y| Site { x, y, z }))
        .collect();
    for s in sites {
        if !keep(s) && flora.view().edible_film_at(s) > 0.0 {
            flora.take_film(s, 1.0e9);
        }
    }
    assert!(flora.view().edible_film_at(face(14, 12)) > 0.0, "fixture: film at the wall's foot");
    for at in [(12, 12), (13, 11), (4, 0), (12, 13)] {
        let mut old = introduce(&w, config(1.5, 1.0, 3.0, false), at, true);
        let want = roam_goal(&mut old, &w, &flora);
        let mut new = introduce(&w, config(1.5, 1.0, 3.0, true), at, true);
        warm(&mut new, &w, &flora);
        let got = roam_goal(&mut new, &w, &flora);
        assert_eq!(got.map(|g| g.1), want.map(|g| g.1), "from {at:?}: same film target");
        assert_eq!(got, want, "from {at:?}: same actions");
    }
}

/// Seeded xorshift: bounded, replayable generation for the property case below.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// **The field's walk distance is the nearest source by single-source route** (the law the
/// multi-source BFS must keep: on reciprocal edges, the distance from any source equals the
/// walk to the nearest one). Random small worlds with both topologies (torus seams, ring
/// walls), raised columns, stacked slabs, closed doors, asymmetric step limits and wall
/// climbing on and off; the reference is a plain BFS from each node over the CSR rows.
#[test]
fn water_fields_indep_multi_source_distance_is_the_nearest_single_source_walk() {
    let mut compared = 0usize;
    for case in 0..40u64 {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15 ^ (case + 1).wrapping_mul(0xD1B5_4A32_D192_ED03));
        let (width, depth) = (5 + r.below(5) as u32, 5 + r.below(5) as u32);
        let topology = if r.below(2) == 0 { Topology::Ring } else { Topology::Torus };
        let mut w = World::empty(Config { width, depth, height: 10, voxel_m: V, topology, ..Config::default() });
        for x in 0..width {
            for z in 0..depth {
                set(&mut w, x, 1, z, Material::Soil);
                let h = [0, 0, 0, 1, 1, 2, 4][r.below(7) as usize];
                for y in 2..2 + h {
                    set(&mut w, x, y, z, Material::Rock);
                }
                match r.below(10) {
                    0 if h <= 2 => set(&mut w, x, 7, z, Material::Rock),
                    1 => set(&mut w, x, 2 + h, z, Material::Door),
                    _ => {}
                }
            }
        }
        let mut c = FaunaConfig::default();
        let p = &mut c.founders[SNAIL.index()];
        p.step_up_m = [V, 2.0 * V][r.below(2) as usize];
        p.step_down_m = [V, 2.0 * V][r.below(2) as usize];
        p.climbs_walls = r.below(2) == 0;
        if r.below(2) == 0 {
            (p.adult_length_m, p.adult_width_m, p.adult_height_m) = (0.1, 0.1, 0.1);
        }
        let g = c.walking_graph(&w.view(), c.founder(SNAIL));
        let nodes: Vec<usize> = g.nodes().collect();
        for &i in &nodes {
            for j in g.neighbours(i) {
                assert!(g.neighbours(j).any(|k| k == i), "case {case}: edge {:?}→{:?} has no way back", g.faces[i], g.faces[j]);
            }
        }
        let sources: Vec<usize> = nodes.iter().copied().filter(|_| r.below(6) == 0).collect();
        let bound = [0u32, 1, 2, 4, 7, 60][r.below(6) as usize];
        let field = g.distances_multi(sources.iter().copied(), bound);
        for &i in &nodes {
            // Plain BFS from i: the first depth at which a source is met, within the bound.
            let mut depth_of = vec![u32::MAX; g.faces.len()];
            depth_of[i] = 0;
            let mut queue = std::collections::VecDeque::from([i]);
            let mut want = None;
            while let Some(n) = queue.pop_front() {
                if sources.contains(&n) {
                    want = Some(depth_of[n]);
                    break;
                }
                if depth_of[n] >= bound {
                    continue;
                }
                for m in g.neighbours(n) {
                    if depth_of[m] == u32::MAX {
                        depth_of[m] = depth_of[n] + 1;
                        queue.push_back(m);
                    }
                }
            }
            let got = (field[i] != u16::MAX).then(|| u32::from(field[i]));
            assert_eq!(got, want, "case {case} ({width}×{depth} {topology:?}), node {:?}, bound {bound}, {} sources",
                g.faces[i], sources.len());
            compared += 1;
        }
    }
    assert!(compared > 1000, "the cases exercised the law ({compared} nodes)");
}


/// An idle teacher opts into reflexes: any movement must come from the water rule.
struct WaterIdle;

impl crate::Controller for WaterIdle {
    fn drive(&mut self, _: &[f64]) -> crate::Response {
        crate::Response::Bounded(Actions::default())
    }
    fn reset(&mut self) {}
    fn layer(&self) -> crate::Layer { crate::Layer::Heuristic }
}

fn wandering_snail(w: &World, fields: bool, leg: f64) -> Fauna {
    let mut c = config(1.5, 0.0, 3.0, fields);
    let p = &mut c.founders[SNAIL.index()];
    p.cruise_body_lengths_per_s = 4.0;
    let am = p.amphibious.as_mut().unwrap();
    am.water_wander_leg_m = leg;
    am.graze_give_up = 0.0;
    am.return_fraction = 0.1;
    am.day_return_fraction = 0.1;
    am.lethal_fraction = 2.0;
    am.dry_ground_s = 1000.0;
    let mut f = introduce(w, c, START, true);
    let id = f.animals()[0].id;
    assert!(f.set_controller(id, Box::new(WaterIdle)));
    f.body_mut(id).mobility.dryness = 0.5;
    f.body_mut(id).mobility.thirsty = true;
    f
}

#[test]
fn water_wander_moves_without_water_in_held_legs() {
    let w = flat(Topology::Torus);
    for fields in [false, true] {
        let mut flora = plants();
        let mut f = wandering_snail(&w, fields, 1.5);
        let id = f.animals()[0].id;
        let start = f.animals()[0].pose;
        warm(&mut f, &w, &flora);
        let first = f.lane(|f| water_reflex(f, 0, &w.view(), &flora.view())).unwrap();
        let goal = f.animals()[0].mobility.water_wander_goal;
        assert!(goal.is_some());
        // A second sample without travel holds the leg instead of redrawing a heading.
        f.lane(|f| water_reflex(f, 0, &w.view(), &flora.view()));
        assert_eq!(f.animals()[0].mobility.water_wander_goal, goal);
        let mut farthest: f64 = 0.0;
        let mut moved_ticks = 0;
        let mut previous = start;
        for _ in 0..80 {
            f.step(&w, &mut flora);
            let a = f.view().animal(id).copied().expect("alive");
            let (dx, dz) = w.config().wrap_m().delta((start.x, start.z), (a.pose.x, a.pose.z));
            farthest = farthest.max(dx.hypot(dz));
            moved_ticks += usize::from((a.pose.x, a.pose.z) != (previous.x, previous.z));
            previous = a.pose;
        }
        assert!(farthest > 2.0 * V && moved_ticks > 20,
            "sustained travel, fields={fields}: {farthest} m over {moved_ticks} moving ticks; {first:?}");
    }
}

#[test]
fn water_wander_zero_keeps_the_idle_snail_still() {
    let w = flat(Topology::Torus);
    for fields in [false, true] {
        let mut flora = plants();
        let mut f = wandering_snail(&w, fields, 0.0);
        let id = f.animals()[0].id;
        let start = f.animals()[0].pose;
        for _ in 0..80 { f.step(&w, &mut flora); }
        let a = f.view().animal(id).copied().expect("alive");
        assert_eq!((a.pose.x, a.pose.z), (start.x, start.z));
        assert!(a.mobility.water_wander_goal.is_none());
    }
}

#[test]
fn water_wander_yields_to_reachable_water_and_walks_to_it() {
    for fields in [false, true] {
        let mut w = flat(Topology::Torus);
        let mut flora = plants();
        let mut f = wandering_snail(&w, fields, 1.5);
        let id = f.animals()[0].id;
        warm(&mut f, &w, &flora);
        assert!(f.lane(|f| water_reflex(f, 0, &w.view(), &flora.view())).is_some());
        assert!(f.animals()[0].mobility.water_wander_goal.is_some());
        let pond = face(12, 16);
        flood(&mut w, pond);
        warm(&mut f, &w, &flora);
        let go = f.lane(|f| water_reflex(f, 0, &w.view(), &flora.view())).unwrap();
        assert_eq!(go.1, key(pond));
        assert!(f.animals()[0].mobility.water_wander_goal.is_none());
        let start = f.animals()[0].pose;
        for _ in 0..40 { f.step(&w, &mut flora); }
        let a = f.view().animal(id).copied().expect("alive");
        let (dx, dz) = w.config().wrap_m().delta((start.x, start.z), (a.pose.x, a.pose.z));
        assert!(dz > V && dx.abs() < dz, "walks toward pond: ({dx}, {dz})");
    }
}

#[test]
fn water_wander_replans_a_shunned_or_finished_leg_and_survives_save() {
    let w = flat(Topology::Torus);
    let flora = plants();
    let mut f = wandering_snail(&w, true, 1.5);
    let id = f.animals()[0].id;
    warm(&mut f, &w, &flora);
    f.lane(|f| water_reflex(f, 0, &w.view(), &flora.view())).unwrap();
    let goal = f.animals()[0].mobility.water_wander_goal.unwrap();
    let mut restored = crate::snapshot::decode(&crate::snapshot::encode(&f)).unwrap();
    assert_eq!(restored.animals()[0].mobility.water_wander_goal, Some(goal));
    warm(&mut restored, &w, &flora);
    assert_eq!(restored.lane(|f| water_reflex(f, 0, &w.view(), &flora.view())),
        f.lane(|f| water_reflex(f, 0, &w.view(), &flora.view())));
    crate::own::Own::run_id(&mut f, id, |own| {
        own.shun_target(id, FaunaCore::walk_key_face(goal), 100);
    }).unwrap();
    f.lane(|f| water_reflex(f, 0, &w.view(), &flora.view())).unwrap();
    let next = f.animals()[0].mobility.water_wander_goal.unwrap();
    assert_ne!(next, goal, "a blocked leg is abandoned");
    // Arrival ends the held leg; a new destination must leave the current face.
    let here = f.animals()[0].site;
    f.body_mut(id).mobility.water_wander_goal = Some(here);
    f.lane(|f| water_reflex(f, 0, &w.view(), &flora.view())).unwrap();
    assert_ne!(f.animals()[0].mobility.water_wander_goal, Some(here));
    f.body_mut(id).mobility.thirsty = false;
    assert!(f.lane(|f| water_reflex(f, 0, &w.view(), &flora.view())).is_none());
    assert!(f.animals()[0].mobility.water_wander_goal.is_none());
}
