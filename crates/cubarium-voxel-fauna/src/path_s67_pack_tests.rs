//! **PATH-S6 / PATH-S7 in the pack** (design/pathfinding-plan-2026-10-18.md §8.1, §9 S6,
//! S7), tested apart from the implementation.
//!
//! - `renew_dens` and `litter_den` pick the den the scan of every face picked before PATH-S6
//!   (the old pick, kept here as the oracle and compared explicitly), and the den worked out
//!   by hand: a roofed face exactly at the radius (on a 3-4-5 diagonal) over a better roofed
//!   face just past it, a roofed face across the ring's seam, and the flooded and trespass
//!   filters on the faces within the radius.
//! - The pack's prey choice (`choose`) takes the best-scored candidate whose strike node lies
//!   within `reach_steps` by route: the first (by score) out of reach and the second decided
//!   on the field; a candidate on another component skipped; a strike node exactly at
//!   `reach_steps` taken and one step short not. Route distances come from the old search
//!   (`distances_oracle`) on the graph the choice reads; the score order is checked as a
//!   precondition through `score` (unchanged code).
//!
//! Worlds are small hand-built plains with roofs, walls and water; every radius and reach is
//! set by the case, nothing tuned is pinned.

use super::*;
use crate::{Activity, Command, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Species};

const VH: Founder = Founder::Chorister;

// ---------------------------------------------------------------------------------------
// Den worlds: 70 × 20 columns at 0.5 m (70 is not a multiple of 32), soil to layer 2.

const DV: f64 = 0.5;
const DW: u32 = 70;
const DD: u32 = 20;
const DH: u32 = 16;
const FLOOR: u32 = 2;

fn den_world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: DW,
        height: DH,
        depth: DD,
        voxel_m: DV,
        seed: 6767,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..DD {
        for x in 0..i64::from(DW) {
            for y in 1..=FLOOR {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn at(x: u32, z: u32) -> Site {
    Site { x, y: FLOOR, z }
}

/// A roof over column `(x, z)` at layer 8 (2.5 m over the floor: covered at `den_cover_m` 3).
fn roof(world: &mut World, x: u32, z: u32) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 8, z, material: Material::Soil });
}

/// A 9 × 9 roof over columns `x0..x0 + 9`, rows 6..15 (x round the ring); returns its
/// faces. Its middle faces see far less sky than a lone roof's: the better dens.
fn slab(world: &mut World, x0: u32) -> Vec<Site> {
    let mut out = Vec::new();
    for dx in 0..9 {
        for z in 6..15 {
            let x = (x0 + dx) % DW;
            roof(world, x, z);
            out.push(at(x, z));
        }
    }
    out
}

/// The best den among `faces` (the quality order alone).
fn best_of(world: &World, glowcap: &cubarium_voxel_flora::SpeciesConfig, fauna: &Fauna, faces: &[Site]) -> Site {
    *faces.iter().min_by(|a, b| quality(world, glowcap, fauna, **a).compare(quality(world, glowcap, fauna, **b))).unwrap()
}

/// A wall the whole depth and height at column `x`.
fn wall(world: &mut World, x: u32) {
    for z in 0..DD {
        for y in FLOOR + 1..DH {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
        }
    }
}

fn flood(world: &mut World, s: Site, depth_m: f64) {
    let v = world.config().voxel_m;
    world.apply(WorldCommand::AddWater { x: i64::from(s.x), y: s.y + 1, z: s.z, volume_m3: depth_m * v * v });
}

fn den_config(search_m: f64) -> FaunaConfig {
    let mut config = FaunaConfig::default();
    config.founding.clearance_margin_m = 0.0;
    (config.route_clearance_m, config.route_line_clearance_m) = (0.0, 0.0);
    let phys = &mut config.founders[VH.index()];
    phys.active = Activity::Nocturnal;
    let pack = phys.pack.as_mut().expect("pack lineage");
    pack.pack_size = 1;
    pack.den_search_m = search_m;
    pack.den_cover_m = 3.0;
    pack.den_radius_m = 1.5;
    pack.territory_radius_m = 1.0;
    pack.den_flood_wade_fraction = 0.5;
    config
}

fn found(fauna: &mut Fauna, world: &World, den: Site) -> u64 {
    fauna.found_pack_sized(world, den, VH, StartingStores::FULL, std::f64::consts::FRAC_PI_2, 1).expect("one adult")
}

fn put(fauna: &mut Fauna, id: u64, s: Site) {
    let mut a = fauna.body_mut(id);
    a.site = s;
    (a.pose.x, a.pose.z) = centre(s, DV);
    a.pose.y_m = crate::surface_m(s.y, DV);
}

fn adult_of(fauna: &Fauna, pack: u64) -> Animal {
    *fauna.animals().iter().find(|a| a.pack.is_some_and(|m| m.pack == pack && !m.pup)).expect("an adult")
}

fn quality(world: &World, glowcap: &cubarium_voxel_flora::SpeciesConfig, fauna: &Fauna, s: Site) -> crate::DenQuality {
    crate::den_quality(&world.view(), glowcap, s, &fauna.config.founder(VH).pack.unwrap())
}

/// **The den pick before PATH-S6** (the oracle): over every face of component `k`, dry,
/// within `den_search_m` of `anchor`, outside other territories; best quality, then nearest,
/// then lowest site.
fn old_den_pick(fauna: &Fauna, world: &World, glowcap: &cubarium_voxel_flora::SpeciesConfig, own: u64, anchor: &Animal) -> Option<Site> {
    let view = world.view();
    let phys = *fauna.config.founder(VH);
    let t = phys.pack.unwrap();
    let v = DV;
    let ring = f64::from(DW) * v;
    let graph = fauna.pack_routes.get(&VH.index()).map(|c| c.graph().clone()).expect("the graph renew_dens read");
    let n = anchor_node(fauna, &graph, anchor, &view).expect("the anchor on the graph");
    let k = graph.components[n];
    graph
        .faces
        .iter()
        .enumerate()
        .filter(|(i, s)| {
            graph.components[*i] == k
                && !flooded(&view, &phys, &t, **s)
                && distance(anchor, centre(**s, v).0, centre(**s, v).1, cubarium_voxel::WrapM::ring(ring, f64::INFINITY)) <= t.den_search_m
                && !trespass(fauna, own, centre(**s, v).0, centre(**s, v).1, &t, v, cubarium_voxel::WrapM::ring(ring, f64::INFINITY))
        })
        .min_by(|(_, a), (_, b)| {
            crate::den_quality(&view, glowcap, **a, &t)
                .compare(crate::den_quality(&view, glowcap, **b, &t))
                .then(distance(anchor, centre(**a, v).0, centre(**a, v).1, cubarium_voxel::WrapM::ring(ring, f64::INFINITY)).total_cmp(&distance(anchor, centre(**b, v).0, centre(**b, v).1, cubarium_voxel::WrapM::ring(ring, f64::INFINITY))))
                .then(a.cmp(b))
        })
        .map(|(_, s)| *s)
}

/// A den scene: the pack founded on a far den that is then flooded (so `renew_dens` looks
/// for another), its adult moved to `anchor`. Returns `(fauna, pack)`.
fn den_scene(world: &mut World, search_m: f64, anchor: Site) -> (Fauna, u64) {
    let mut fauna = Fauna::new(den_config(search_m));
    fauna.set_births_enabled(false);
    let old = at(45, 2);
    let pack = found(&mut fauna, world, old);
    let id = adult_of(&fauna, pack).id;
    put(&mut fauna, id, anchor);
    let wade = { let p = fauna.config.founder(VH); p.wade_depth_m(&p.adult_body()) };
    flood(world, old, 2.0 * wade);
    (fauna, pack)
}

/// Runs `renew_dens` and returns the new den, checked against the oracle computed on the
/// same graph and state just before.
fn renew(fauna: &mut Fauna, world: &World, pack: u64, what: &str) -> Site {
    let flora = Flora::new(FloraConfig::default());
    let glowcap = flora.config().species(Species::Glowcap);
    let view = world.view();
    let _ = fauna.pack_routes(&view, VH);
    let anchor = adult_of(fauna, pack);
    let want = old_den_pick(fauna, world, glowcap, pack, &anchor);
    let before = fauna.pack(pack).unwrap().den;
    fauna.lane(|cx| renew_dens(cx, &view, glowcap));
    let den = fauna.pack(pack).unwrap().den;
    match want {
        Some(w) => assert_eq!(den, w, "{what}: renew_dens picked {den:?}, the scan of every face {w:?}"),
        None => assert_eq!(den, before, "{what}: no face for the scan, yet the den moved to {den:?}"),
    }
    den
}

fn apart(a: (f64, f64), s: Site) -> f64 {
    let ring = f64::from(DW) * DV;
    let (cx, cz) = centre(s, DV);
    let (dx, dz) = crate::pose::wrapped_delta(a.0, a.1, cx, cz, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
    dx.hypot(dz)
}

/// Bugs caught: the column read dropping a face exactly at `den_search_m` on a diagonal row
/// (3-4-5: offsets 1.5 m and 2 m, 2.5 m away), or the distance filter lost so a better
/// roofed face past the radius (a slab 3 m away and on) is taken; with the radius a hair under 2.5 m, the face at 2.5 m
/// no longer taken.
#[test]
fn renew_dens_takes_the_roof_exactly_at_the_radius_over_a_better_one_just_past_it() {
    let flora = Flora::new(FloraConfig::default());
    let glowcap = flora.config().species(Species::Glowcap);
    let anchor = at(20, 10);
    let inside = at(23, 14);
    for (search_m, want_inside) in [(2.5, true), (2.5 - 1e-9, false)] {
        let mut world = den_world();
        roof(&mut world, inside.x, inside.z);
        // A slab past the radius: its nearest face (26, 10) 3 m away.
        let past = slab(&mut world, 26);
        let (mut fauna, pack) = den_scene(&mut world, search_m, anchor);
        let p = centre(anchor, DV);
        assert_eq!(apart(p, inside), 2.5, "fixture: the inside roof exactly 2.5 m away");
        assert!(past.iter().all(|&s| apart(p, s) > 2.5));
        let better = best_of(&world, glowcap, &fauna, &past);
        assert_eq!(
            quality(&world, glowcap, &fauna, better).compare(quality(&world, glowcap, &fauna, inside)),
            std::cmp::Ordering::Less,
            "fixture: a face past the radius is the better den"
        );
        let den = renew(&mut fauna, &world, pack, &format!("search {search_m}"));
        if want_inside {
            assert_eq!(den, inside, "the roof exactly at the radius");
        } else {
            assert!(!quality(&world, glowcap, &fauna, den).roofed(), "radius {search_m}: no roof within it, took {den:?}");
            assert!(apart(p, den) <= search_m);
        }
    }
}

/// Bug caught: the column read clamping at the seam instead of wrapping: the only roofed
/// face within the radius is 4 columns west across it.
#[test]
fn renew_dens_takes_a_roof_across_the_seam() {
    let flora = Flora::new(FloraConfig::default());
    let glowcap = flora.config().species(Species::Glowcap);
    let mut world = den_world();
    let across = at(DW - 3, 10);
    roof(&mut world, across.x, across.z);
    let past = slab(&mut world, DW - 15);
    let anchor = at(1, 10);
    let (mut fauna, pack) = den_scene(&mut world, 2.5, anchor);
    assert_eq!(apart(centre(anchor, DV), across), 2.0);
    assert!(past.iter().all(|&s| apart(centre(anchor, DV), s) > 2.5));
    let better = best_of(&world, glowcap, &fauna, &past);
    assert_eq!(quality(&world, glowcap, &fauna, better).compare(quality(&world, glowcap, &fauna, across)), std::cmp::Ordering::Less);
    assert_eq!(renew(&mut fauna, &world, pack, "seam"), across);
}

/// Bugs caught: the flooded filter or the trespass filter lost on the faces read off the
/// columns. Two roofs within the radius; each in turn flooded (water past the flood share and
/// under the wade, so still a graph node) or inside another pack's territory: the other
/// is taken. A face exactly `territory_radius_m` from the other den is outside it.
#[test]
fn renew_dens_keeps_the_flooded_and_trespass_filters() {
    let anchor = at(20, 10);
    let (r1, r2) = (at(23, 14), at(20, 13));
    for case in 0..4 {
        let mut world = den_world();
        roof(&mut world, r1.x, r1.z);
        roof(&mut world, r2.x, r2.z);
        let (mut fauna, pack) = den_scene(&mut world, 2.5, anchor);
        let phys = *fauna.config.founder(VH);
        let t = phys.pack.unwrap();
        let (wade, limit) = (phys.wade_depth_m(&phys.adult_body()), t.den_flood_wade_fraction * phys.wade_depth_m(&phys.adult_body()));
        let (blocked, want) = if case % 2 == 0 { (r1, r2) } else { (r2, r1) };
        if case < 2 {
            flood(&mut world, blocked, 0.5 * (limit + wade));
            let g = fauna.pack_routes(&world.view(), VH);
            assert!(flooded(&world.view(), &phys, &t, blocked), "fixture: flooded");
            assert!(g.face(blocked).is_some_and(|i| g.is_node(i)), "fixture: still a node (under the wade)");
        } else {
            // Another pack's den one column diagonally off the blocked roof (0.71 m), and
            // the other roof at least `territory_radius_m` from it.
            let other = Site { x: blocked.x + 1, z: blocked.z + 1, ..blocked };
            found(&mut fauna, &world, other);
            assert!(apart(centre(other, DV), want) >= t.territory_radius_m, "fixture: the other roof is outside the territory");
        }
        let den = renew(&mut fauna, &world, pack, &format!("case {case}"));
        assert_eq!(den, want, "case {case}: {blocked:?} blocked, {want:?} expected");
    }
}

/// **The litter pick before PATH-S6** (the oracle): over every node, the most pups within
/// `den_radius_m`, then the best den, then the nearest to a pup, then the lowest site.
fn old_litter_pick(fauna: &Fauna, view: &VoxelView<'_>, glowcap: &cubarium_voxel_flora::SpeciesConfig, graph: &crate::encounter::RouteGraph, own: u64) -> Option<Site> {
    let phys = *fauna.config.founder(VH);
    let t = phys.pack.unwrap();
    let v = DV;
    let ring = f64::from(DW) * v;
    let pups: Vec<&Animal> = fauna.animals().iter().filter(|a| a.pack.is_some_and(|m| m.pack == own && m.pup)).collect();
    let mut best: Option<(usize, crate::DenQuality, f64, Site)> = None;
    for s in graph.nodes().map(|i| graph.faces[i]) {
        let (x, z) = centre(s, v);
        let near = pups.iter().map(|p| distance(p, x, z, cubarium_voxel::WrapM::ring(ring, f64::INFINITY))).fold(f64::INFINITY, f64::min);
        if !(near <= t.den_radius_m) || flooded(view, &phys, &t, s) || trespass(fauna, own, x, z, &t, v, cubarium_voxel::WrapM::ring(ring, f64::INFINITY)) {
            continue;
        }
        let held = pups.iter().filter(|p| distance(p, x, z, cubarium_voxel::WrapM::ring(ring, f64::INFINITY)) <= t.den_radius_m).count();
        let q = crate::den_quality(view, glowcap, s, &t);
        let better = best.as_ref().is_none_or(|(bh, bq, bn, bs)| {
            held.cmp(bh).reverse().then(q.compare(*bq)).then(near.total_cmp(bn)).then(s.cmp(bs)) == std::cmp::Ordering::Less
        });
        if better {
            best = Some((held, q, near, s));
        }
    }
    best.map(|(_, _, _, s)| s)
}

/// Litter scenes: walls at x 10 and 45 cut the ring in two; the den at (20, 10) on one side,
/// the litter on the other (the side that spans the seam), so it cannot walk home.
fn litter_scene(world: &mut World, pups_at: &[Site]) -> (Fauna, u64, Vec<u64>) {
    wall(world, 10);
    wall(world, 45);
    let mut fauna = Fauna::new(den_config(2.5));
    fauna.set_births_enabled(false);
    let pack = found(&mut fauna, world, at(20, 10));
    let pups = fauna.whelp(&world.view(), pack, pups_at.len() as u32).expect("the breeder pays");
    for (&id, &s) in pups.iter().zip(pups_at) {
        put(&mut fauna, id, s);
    }
    fauna.tick = 0;
    (fauna, pack, pups)
}

/// Runs `litter_den` and checks it against the oracle on the same graph.
fn litter_pick(fauna: &mut Fauna, world: &World, pack: u64, what: &str) -> Option<Site> {
    let flora = Flora::new(FloraConfig::default());
    let glowcap = flora.config().species(Species::Glowcap);
    let view = world.view();
    let graph = fauna.pack_routes(&view, VH);
    let rec = *fauna.pack(pack).unwrap();
    let phys = *fauna.config.founder(VH);
    let t = phys.pack.unwrap();
    let pups: Vec<&Animal> = fauna.animals().iter().filter(|a| a.pack.is_some_and(|m| m.pack == pack && m.pup)).collect();
    assert!(!litter_walks_home(&view, &graph, rec.den, &pups, &phys), "fixture: the litter cannot walk home");
    let got = litter_den(fauna, &view, glowcap, &graph, &rec, &t, &phys);
    let want = old_litter_pick(fauna, &view, glowcap, &graph, pack);
    assert_eq!(got, want, "{what}: litter_den against the scan of every node");
    got
}

/// Bugs caught: the column read about a pup clamping at the seam or dropping a face exactly
/// `den_radius_m` away: the only roofed face within the radius is 3 columns (1.5 m) across
/// the seam; a better roof past the radius (a slab 3 m away and on) is not taken. Flooded, it is not taken either.
#[test]
fn litter_den_takes_the_roof_exactly_at_the_radius_across_the_seam() {
    let flora = Flora::new(FloraConfig::default());
    let glowcap = flora.config().species(Species::Glowcap);
    let pup = at(DW - 2, 10);
    let across = at(1, 10);
    for wet in [false, true] {
        let mut world = den_world();
        roof(&mut world, across.x, across.z);
        let past = slab(&mut world, DW - 16);
        let (mut fauna, pack, _) = litter_scene(&mut world, &[pup]);
        assert_eq!(apart(centre(pup, DV), across), 1.5, "fixture: exactly den_radius_m across the seam");
        assert!(past.iter().all(|&s| apart(centre(pup, DV), s) > 1.5));
        let better = best_of(&world, glowcap, &fauna, &past);
        assert_eq!(quality(&world, glowcap, &fauna, better).compare(quality(&world, glowcap, &fauna, across)), std::cmp::Ordering::Less);
        if wet {
            let phys = *fauna.config.founder(VH);
            let t = phys.pack.unwrap();
            let (wade, limit) = (phys.wade_depth_m(&phys.adult_body()), t.den_flood_wade_fraction * phys.wade_depth_m(&phys.adult_body()));
            flood(&mut world, across, 0.5 * (limit + wade));
            assert!(flooded(&world.view(), &phys, &t, across));
        }
        let got = litter_pick(&mut fauna, &world, pack, &format!("wet {wet}")).expect("a face near the pup");
        if wet {
            assert_ne!(got, across, "a flooded face is no den");
            assert!(!quality(&world, glowcap, &fauna, got).roofed());
        } else {
            assert_eq!(got, across);
        }
        assert!(apart(centre(pup, DV), got) <= 1.5);
    }
}

/// Bugs caught: faces near two pups read twice or the union of the reads missing one pup's
/// columns: the roofed face holding both pups (exactly at the radius of one) beats the roofs
/// that hold one; another pack's den beside it makes it trespass, and the pick moves.
#[test]
fn litter_den_holds_the_most_pups_and_keeps_the_trespass_filter() {
    let (p1, p2) = (at(50, 10), at(52, 10));
    let both = at(53, 10);
    for trespassed in [false, true] {
        let mut world = den_world();
        roof(&mut world, both.x, both.z);
        for x in 55..=57 {
            for z in 9..=11 {
                roof(&mut world, x, z);
            }
        }
        let (mut fauna, pack, _) = litter_scene(&mut world, &[p1, p2]);
        assert_eq!(apart(centre(p1, DV), both), 1.5);
        assert!(apart(centre(p1, DV), at(55, 10)) > 1.5 && apart(centre(p2, DV), at(55, 10)) <= 1.5);
        if trespassed {
            found(&mut fauna, &world, at(54, 11));
        }
        let got = litter_pick(&mut fauna, &world, pack, &format!("trespassed {trespassed}")).expect("a face near the pups");
        if trespassed {
            assert_ne!(got, both, "inside another pack's territory");
        } else {
            assert_eq!(got, both, "the roofed face holding both pups");
        }
    }
}

// ---------------------------------------------------------------------------------------
// The prey choice: a plain 70 × 16 at 0.25 m, soil to layer 2.

const CV: f64 = 0.25;
const CW: u32 = 70;
const CD: u32 = 16;
const CH: u32 = 10;

fn choice_world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: CW,
        height: CH,
        depth: CD,
        voxel_m: CV,
        seed: 6768,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..CD {
        for x in 0..i64::from(CW) {
            for y in 1..=FLOOR {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn choice_wall(world: &mut World, x: u32) {
    for z in 0..CD {
        for y in FLOOR + 1..CH {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
        }
    }
}

fn place_at(fauna: &mut Fauna, id: u64, col: u32, row: u32) {
    let mut a = fauna.body_mut(id);
    a.site = Site { x: col, y: FLOOR, z: row };
    a.pose.x = (f64::from(col) + 0.5) * CV;
    a.pose.z = (f64::from(row) + 0.5) * CV;
    a.pose.y_m = crate::surface_m(FLOOR, CV);
    a.pose.heading_rad = std::f64::consts::FRAC_PI_2;
}

struct ChoiceCase {
    world: World,
    fauna: Fauna,
    pack: u64,
    member: usize,
    prey: Vec<u64>,
}

/// A one-adult pack at column (12, 8) with sight all round, and a grown frondgrazer at each
/// of `prey_cols` (row 8), sensed once on the open plain; `walls` (whole-depth columns) are
/// built after the sensing, so the tracks stand and only the routes change.
fn choice_case(prey_cols: &[u32], walls: &[u32]) -> ChoiceCase {
    let mut world = choice_world();
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.founders[VH.index()].pack.as_mut().unwrap().pack_size = 1;
    c.founders[VH.index()].senses = crate::SenseTable {
        live: true,
        sight_m: 7.0,
        sight_night_m: 7.0,
        sight_still_fraction: 1.0,
        sight_half_angle_deg: 180.0,
        ..crate::SenseTable::default()
    };
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    assert!(fauna.apply(&world, Command::FoundPack { den: Site { x: 12, y: FLOOR, z: 8 }, founder: VH, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let pack = fauna.packs()[0].id;
    let hound = adult_of(&fauna, pack).id;
    place_at(&mut fauna, hound, 12, 8);
    let mut prey = Vec::new();
    for &col in prey_cols {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x: i64::from(col), z: 8, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
        let id = fauna.animals().last().unwrap().id;
        place_at(&mut fauna, id, col, 8);
        prey.push(id);
    }
    fauna.tick += 1;
    crate::perception::sense_pass_on(&mut fauna, &world.view(), false, 1.0, 1);
    for &x in walls {
        choice_wall(&mut world, x);
    }
    let member = fauna.animals().iter().position(|a| a.id == hound).unwrap();
    ChoiceCase { world, fauna, pack, member, prey }
}

impl ChoiceCase {
    fn ring(&self) -> f64 {
        f64::from(CW) * CV
    }

    /// Each prey's strike node and its route distance from the member's node (the old search,
    /// unbounded; `None` off its field), and the member's node.
    fn routes(&mut self) -> (usize, Vec<(Option<usize>, Option<u32>)>) {
        let view = self.world.view();
        let routes = self.fauna.pack_routes(&view, VH);
        let a = self.fauna.animals()[self.member];
        let phys = *self.fauna.config.founder(VH);
        let (geometry, h) = (phys.body_at(a.body), phys.active_hunter().unwrap());
        let (own_r, _) = node_radii(&geometry, &h, CV);
        let from = routes.node_near(a.site, (a.pose.x, a.pose.z), own_r).expect("the member on its graph");
        let field = routes.distances_oracle(from, u32::MAX);
        let ring = self.ring();
        let known = known(&self.fauna, self.member, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
        let out = self
            .prey
            .iter()
            .map(|&id| {
                let k = known.iter().find(|k| k.id == id).expect("fixture: the prey sensed");
                let j = strike_node(&routes, k, height_of(&self.fauna, id), &geometry, &h, CV);
                (j, j.and_then(|j| field.get(&j).copied()))
            })
            .collect();
        (from, out)
    }

    /// The scores of the prey, as the choice weighs them (`n` members at hand).
    fn scores(&self, n: u32) -> Vec<f64> {
        let ring = self.ring();
        let t = self.fauna.config.founder(VH).pack.unwrap();
        let known = known(&self.fauna, self.member, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
        self.prey
            .iter()
            .map(|&id| {
                let k = known.iter().find(|k| k.id == id).unwrap();
                let o = *self.fauna.view().animal(id).unwrap();
                assert!(prospect(&self.fauna, self.member, &o, k, n, cubarium_voxel::WrapM::ring(ring, f64::INFINITY)) > 0.0, "fixture: prey {id} has a prospect");
                score(&self.fauna, self.member, &o, k, n, &t, cubarium_voxel::WrapM::ring(ring, f64::INFINITY))
            })
            .collect()
    }

    /// The choice with `reach_steps` exactly `steps`: the chosen prey's id.
    fn choose_within(&mut self, steps: u32, n: u32) -> Option<u64> {
        let phys = *self.fauna.config.founder(VH);
        let cruise = self.fauna.config.manifest(VH).cruise_m_per_s;
        let mut t = phys.pack.unwrap();
        t.select_min_prospect = 0.0;
        t.route_reach_fraction = (f64::from(steps) + 0.5) * CV / (cruise * t.chase_give_up_s);
        assert_eq!(reach_steps(&t, cruise, CV), steps, "fixture: the reach set to {steps} steps");
        let a = self.fauna.animals()[self.member];
        let (geometry, h) = (phys.body_at(a.body), phys.active_hunter().unwrap());
        let view = self.world.view();
        let ring = self.ring();
        let (best, _) = self.fauna.lane(|cx| choose(cx, self.member, &view, self.pack, VH, &t, &geometry, &h, cruise, n, cubarium_voxel::WrapM::ring(ring, f64::INFINITY), None, 0.0, Weigh::Choice));
        best.map(|c| c.id)
    }
}

const N: u32 = 6;

/// Bugs caught: a later candidate judged by the first one's bounded search (or by a field
/// from the wrong node or bound), the field's bound off by one. A wall at column 16 sends the
/// route to the nearer prey A (column 20) the long way round the ring; B (column 2) is
/// farther in a line and nearer by route. A ranks first by score: within A's route distance
/// A is taken (the bounded search, at exactly that bound); one short of it B, on the field;
/// exactly at B's distance B, one short of it nothing.
#[test]
fn choose_decides_a_second_candidate_on_the_field_when_the_first_is_out_of_reach() {
    let mut case = choice_case(&[20, 2], &[16]);
    let s = case.scores(N);
    assert!(s[0] > s[1], "fixture: the nearer prey ranks first ({s:?})");
    let (_, r) = case.routes();
    let (da, db) = (r[0].1.expect("A on the field"), r[1].1.expect("B on the field"));
    assert!(da > db + 2, "fixture: A ({da} steps) farther by route than B ({db})");
    let (a, b) = (case.prey[0], case.prey[1]);
    assert_eq!(case.choose_within(da, N), Some(a), "reach {da}: A, exactly at the bound");
    assert_eq!(case.choose_within(da - 1, N), Some(b), "reach {}: A one step past, B on the field", da - 1);
    assert_eq!(case.choose_within(db, N), Some(b), "reach {db}: B exactly at the bound");
    assert_eq!(case.choose_within(db - 1, N), None, "reach {}: neither", db - 1);
}

/// Bugs caught: a strike node on another component answered yes (or the component test
/// inverted, skipping every candidate on the member's own). Walls at columns 16 and 26 pen
/// the first-ranked prey A in; B outside is taken at any reach that holds it.
#[test]
fn choose_skips_a_candidate_on_another_component() {
    let mut case = choice_case(&[20, 2], &[16, 26]);
    let s = case.scores(N);
    assert!(s[0] > s[1], "fixture: the penned prey ranks first ({s:?})");
    let (from, r) = case.routes();
    let routes = case.fauna.pack_routes(&case.world.view(), VH);
    let ja = r[0].0.expect("A has a strike node in its pen");
    assert_ne!(routes.components[ja], routes.components[from], "fixture: A on another component");
    assert_eq!(r[0].1, None);
    let db = r[1].1.expect("B on the field");
    let b = case.prey[1];
    for steps in [db, db + 1, 4 * db, 100_000] {
        assert_eq!(case.choose_within(steps, N), Some(b), "reach {steps}");
    }
    assert_eq!(case.choose_within(db - 1, N), None);
}

/// Bug caught: the bounded search stopping one short (or one past) the bound: one prey, its
/// strike node exactly `reach_steps` away is taken, one step past it is not, on the open
/// plain and the long way round a wall.
#[test]
fn choose_takes_a_strike_node_exactly_at_reach_steps() {
    for walls in [&[][..], &[16][..]] {
        let mut case = choice_case(&[20], walls);
        let (_, r) = case.routes();
        let d = r[0].1.expect("on the field");
        assert_eq!(case.choose_within(d, N), Some(case.prey[0]), "walls {walls:?}: at {d}");
        assert_eq!(case.choose_within(d - 1, N), None, "walls {walls:?}: at {}", d - 1);
    }
}

