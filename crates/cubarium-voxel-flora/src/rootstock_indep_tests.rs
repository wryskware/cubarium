//! **The reed's rootstock, independent pass** (REED-ROOTSTOCK, Wrysk 2026-12-08;
//! `design/flora.md` "Siphonreed", `design/lake-drawdown-plan-2026-12-08.md` item 5): a reed
//! bed is rootstock in the mud with shoots on top. Dry mud and deep water end the shoots,
//! not the stand; the shoots come up again where the water is right, out of the reserve;
//! runners lay rootstock across the lake bed even where no shoot can stand yet, and never
//! on dry land off it. Every other species behaves as before. A child of `step`.
//!
//! Every test runs on one small lake whose floor list is the world's own
//! (`World::lake_drain`, declared through the map loader's [`map::drained_with`]), with its
//! water raised and lowered by hand, and the reed's water knobs set by the test (nothing
//! tuned is pinned). A strip one voxel deep at 0.25 m, bedrock under it:
//!
//! ```text
//!  x:     0     1      2      3      4      5      6
//!       wall  land   bed    bed    bed    bed   wall
//!  face   -   y 5    y 4    y 3    y 2    y 1     -
//! ```
//!
//! The lake's floor list is the void cell over each bed face; x 1 is dry land off the bed.
//! The water fills the lake's columns up to a row: `HIGH` row 5, `MID` row 4, `LOW` row 3.
//! With the test's band (shoots need 0.1 m on or beside the face and drown past 0.6 m;
//! runners lay rootstock under at most 0.9 m), worked by hand from
//! `standing_water_beside` (a neighbour's water counts when its surface reaches the
//! bottom of the face's own voxel) and the depth over each face:
//!
//! ```text
//!         depth over face (m)        in the shoots' band?        rootstock laid there?
//!         x1   x2   x3   x4   x5     x1  x2  x3  x4  x5          (bed, out of band, ≤ 0.9)
//! HIGH    0    .25  .5   .75  1.0    in  in  in  out out         x4
//! MID     0    0    .25  .5   .75    out in  in  in  out         x5
//! LOW     0    0    0    .25  .5     out out in  in  in          x2
//! ```
//!
//! (x1 at HIGH and x2 at MID are margins: their water is the neighbour's, lapping at them.)

use super::*;
use crate::{Command, Flora, FloraConfig, Species, Stand};
use cubarium_voxel::map::{self, Declarations, MapMeta};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const REED: Species = Species::Siphonreed;

/// The water's top row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    High = 5,
    Mid = 4,
    Low = 3,
}
use Level::{High, Low, Mid};

/// The support face of each column of land, x 1 to 5.
const FACE: [(u32, u32); 5] = [(1, 5), (2, 4), (3, 3), (4, 2), (5, 1)];

fn site(x: u32) -> Site {
    let y = FACE.iter().find(|f| f.0 == x).expect("a land column").1;
    Site { x, y, z: 0 }
}

/// The table above, by hand: whether a reed's shoots stand on `x` at `level`.
fn in_band(level: Level, x: u32) -> bool {
    match level {
        High => matches!(x, 1..=3),
        Mid => matches!(x, 2..=4),
        Low => matches!(x, 3..=5),
    }
}

/// The table above, by hand: where a runner lays dormant rootstock at `level`.
fn rootstock_site(level: Level, x: u32) -> bool {
    matches!((level, x), (High, 4) | (Mid, 5) | (Low, 2))
}

/// The lake, empty of water. `bed` adds columns to the floor list (the control that puts
/// the dry land on the bed).
fn lake_with(extra_bed: &[u32]) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 7,
        height: 10,
        depth: 1,
        voxel_m: 0.25,
        seed: 11,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let set = |w: &mut World, x: i64, y: u32, material: Material| {
        w.apply(WorldCommand::SetMaterial { x, y, z: 0, material });
    };
    for x in 0..7i64 {
        set(&mut w, x, 0, Material::Bedrock);
    }
    for y in 1..=8 {
        set(&mut w, 0, y, Material::Rock);
        set(&mut w, 6, y, Material::Rock);
    }
    for (x, top) in FACE {
        for y in 1..=top {
            set(&mut w, i64::from(x), y, Material::Soil);
        }
    }
    // The floor list: the void cell over each face of the bed.
    let mut drain: Vec<(u32, u32, u32)> = FACE.iter().filter(|f| f.0 >= 2).map(|&(x, y)| (x, y + 1, 0)).collect();
    for &x in extra_bed {
        drain.push((x, site(x).y + 1, 0));
    }
    let c = w.config().clone();
    let meta = MapMeta {
        format: 1,
        name: "rootstock-lake".into(),
        required_capabilities: Vec::new(),
        width: c.width,
        height: c.height,
        depth: c.depth,
        voxel_m: c.voxel_m,
        topology: c.topology,
        material_encoding: String::new(),
        axis_order: String::new(),
        resolved_config: c,
        declarations: Declarations { lake_drain: drain, ..Declarations::default() },
        provenance: Default::default(),
        water_intent: None,
        population_intent: None,
        water_bin: None,
        terrain_bin_digest: String::new(),
        terrain_digest: String::new(),
        water_digest: None,
        population_digest: None,
        water_identity: None,
    };
    let mut w = map::drained_with(&w, &meta).expect("the lake's declarations are valid");
    assert!(!w.lake_drain().is_empty(), "fixture: the world carries its floor list");
    // The soil at field capacity (the loader leaves it dry): the pore gate is not the one
    // under test.
    let pore = w.config().materials.pore_capacity(Material::Soil)
        * cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil)
        * w.config().voxel_volume();
    for (x, top) in FACE {
        for y in 1..=top {
            set(&mut w, i64::from(x), y, Material::Air);
            w.apply(WorldCommand::AddWater { x: i64::from(x), y, z: 0, volume_m3: pore });
            set(&mut w, i64::from(x), y, Material::Soil);
        }
    }
    assert!(w.view().pore_at(3, 3, 0) > 0.0, "fixture: wet soil");
    w
}

fn lake() -> World {
    lake_with(&[])
}

/// Fill the lake's columns (x 2 to 5) to `level`'s row and empty them above it.
fn set_level(w: &mut World, level: Level) {
    let cell = w.config().voxel_volume();
    for &(x, face) in &FACE[1..] {
        for y in face + 1..=7 {
            let have = w.view().free_at(i64::from(x), y, 0) * cell;
            let want = if y <= level as u32 { cell } else { 0.0 };
            if want > have {
                w.apply(WorldCommand::AddWater { x: i64::from(x), y, z: 0, volume_m3: want - have });
            } else if have > want {
                w.apply(WorldCommand::RemoveWater { x: i64::from(x), y, z: 0, volume_m3: have - want });
            }
        }
    }
}

/// The plant steps in `seconds`: `Flora::step` is a plant step of one tick.
fn steps(seconds: f64) -> usize {
    (seconds / DT).round() as usize
}

/// The default table with the reed's water band set by the test: 0.1 m to stand, 0.6 m to
/// drown, rootstock under 0.9 m, shoots dying back whole after a second out of the band, no
/// pore or canopy gate. Nothing reproduces and the temperature factor is off.
fn config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.upkeep_q10 = 1.0;
    let sc = c.species_mut(REED);
    sc.water_depth_min_m = 0.1;
    sc.drown_depth_m = 0.6;
    sc.rootstock_depth_m = 0.9;
    sc.rootstock_after_s = 1.0;
    sc.cure_shed = 1.0;
    sc.runner_reach = 1;
    // Neither the pore gate (the reed's asks for soil wetter than field capacity, as the
    // lake's mud would be) nor the canopy gate (the newborn's income at this mud's
    // moisture) is under test: only the water band decides where shoots may come up.
    sc.establish_water_min = 0.0;
    sc.establish_light_margin = 0.0;
    sc.propagule_rate = 0.0;
    sc.clonal_share = 0.0;
    c
}

fn seed(flora: &mut Flora, world: &World, species: Species, x: u32) {
    let wood = flora.config.species(species).wood_max;
    assert!(flora.apply(world, Command::SeedOnFace { site: site(x), species, wood }), "seeded on x {x}");
}

fn at(flora: &Flora, x: u32) -> Option<Stand> {
    flora.stands.iter().copied().find(|s| s.site == site(x))
}

fn alive(flora: &Flora, x: u32) -> Stand {
    at(flora, x).unwrap_or_else(|| panic!("a stand lives on x {x}: {:?}", flora.stands))
}

#[test]
fn the_lake_has_the_hand_worked_band() {
    let mut world = lake();
    let c = config();
    let sc = c.species(REED);
    for level in [High, Mid, Low] {
        set_level(&mut world, level);
        let view = world.view();
        for &(x, _) in &FACE {
            assert_eq!(in_water_band(&view, site(x), sc), in_band(level, x), "{level:?} x {x}");
        }
    }
    // The bed the layer reads is the world's floor list: x 2 to 5, not the land.
    let bed = crate::seeds::LakeBed::of(&world);
    let view = world.view();
    for &(x, _) in &FACE {
        assert_eq!(bed.holds(&view, site(x)), x >= 2, "x {x} on the bed");
    }
}

/// Churn at the band's edge: out-of-band spells shorter than `rootstock_after_s`, each
/// broken by a moment back in the band, keep the shoots, however long they add up to. A
/// spell longer than that ends them and the stand lives on, dormant; the water back, it
/// wakes and its reserve pays for the new shoots. The reserve never goes negative.
#[test]
fn a_reed_at_the_edge_keeps_its_shoots_through_churn_and_dies_back_only_in_a_long_drought() {
    let mut world = lake();
    let mut flora = Flora::new(config());
    let after = flora.config.species(REED).rootstock_after_s;
    set_level(&mut world, High);
    seed(&mut flora, &world, REED, 2);
    let mut min_reserve = f64::INFINITY;
    let mut step = |flora: &mut Flora, world: &mut World| {
        flora.step(world);
        let s = alive(flora, 2);
        assert!(s.reserve.is_finite() && s.foliage.is_finite(), "{s:?}");
        min_reserve = min_reserve.min(s.reserve);
        s
    };
    for _ in 0..5 {
        step(&mut flora, &mut world);
    }
    // Six dry spells of three quarters of the hold, four and a half holds in all.
    let spell = steps(0.75 * after);
    for round in 0..6 {
        set_level(&mut world, Low);
        for t in 0..spell {
            let s = step(&mut flora, &mut world);
            assert!(!s.cured && s.foliage > 0.0, "round {round} tick {t}: the shoots stand: {s:?}");
        }
        set_level(&mut world, High);
        let s = step(&mut flora, &mut world);
        assert!(!s.cured && s.foliage > 0.0, "round {round}: back in the band");
    }
    // One long drought: the shoots die back at the hold, not before, and the stand lives.
    set_level(&mut world, Low);
    let mut died_back_at = None;
    for t in 1..=steps(1.5 * after) {
        let s = step(&mut flora, &mut world);
        if s.cured && died_back_at.is_none() {
            died_back_at = Some(t);
        }
        if died_back_at.is_none() {
            assert!(s.foliage > 0.0, "tick {t}: green until the hold");
        }
    }
    let t = died_back_at.expect("the shoots died back in a drought half again as long as the hold");
    let held = t as f64 * DT;
    assert!(held >= after - 1e-9 && held < after + 2.0 * DT, "died back after {held} s, hold {after} s");
    let dormant = alive(&flora, 2);
    assert!(dormant.cured && dormant.foliage == 0.0, "dormant, no shoots: {dormant:?}");
    // The water back: it wakes on the next step, and the new shoots came out of the reserve
    // (a stand with no foliage earns nothing that tick).
    set_level(&mut world, High);
    let woke = step(&mut flora, &mut world);
    assert!(!woke.cured && woke.foliage > 0.0, "it sprouts: {woke:?}");
    assert!(
        dormant.reserve - woke.reserve >= woke.foliage,
        "the reserve paid for the shoots: reserve {} -> {}, foliage {}",
        dormant.reserve,
        woke.reserve,
        woke.foliage
    );
    assert!(min_reserve >= 0.0, "the reserve never went negative: {min_reserve}");
}

/// A rootstock woken with almost nothing in reserve builds no more shoot than it holds,
/// and its reserve does not go negative.
#[test]
fn a_rootstock_woken_on_a_thin_reserve_does_not_overdraw_it() {
    let mut world = lake();
    let mut flora = Flora::new(config());
    set_level(&mut world, Low);
    seed(&mut flora, &world, REED, 2);
    for _ in 0..steps(1.5 * flora.config.species(REED).rootstock_after_s) {
        flora.step(&mut world);
    }
    assert!(alive(&flora, 2).cured, "fixture: dormant on the dry shelf");
    let i = flora.stands.iter().position(|s| s.site == site(2)).unwrap();
    let thin = 1e-6 * flora.stands[i].wood;
    flora.stands[i].reserve = thin;
    set_level(&mut world, High);
    flora.step(&mut world);
    let s = alive(&flora, 2);
    assert!(!s.cured, "it wakes");
    assert!(s.reserve >= 0.0 && s.foliage >= 0.0, "nothing negative: {s:?}");
    assert!(s.foliage <= thin, "no more shoot than its reserve held: foliage {} reserve was {thin}", s.foliage);
}

/// The moving lake: as the water falls the shelf it leaves dies back and the reeds the
/// deep water had put to sleep sprout; as it rises again the shelf sprouts and the deep
/// reeds sleep. Every stand lives through it, each in the state the band table gives.
#[test]
fn reeds_follow_the_water_as_the_lake_falls_and_rises() {
    let mut world = lake();
    let mut flora = Flora::new(config());
    let hold = steps(1.5 * flora.config.species(REED).rootstock_after_s);
    set_level(&mut world, High);
    for x in 2..=5 {
        seed(&mut flora, &world, REED, x);
    }
    for level in [High, Low, High, Mid] {
        set_level(&mut world, level);
        for _ in 0..hold {
            flora.step(&mut world);
            assert!(flora.death_log().is_empty(), "{level:?}: no reed dies: {:?}", flora.death_log());
        }
        for x in 2..=5 {
            let s = alive(&flora, x);
            if in_band(level, x) {
                assert!(!s.cured && s.foliage > 0.0, "{level:?} x {x}: shoots up: {s:?}");
            } else {
                assert!(s.cured && s.foliage == 0.0, "{level:?} x {x}: dormant: {s:?}");
            }
            assert!(s.reserve >= 0.0, "{level:?} x {x}: {s:?}");
        }
    }
}

/// A save made with dormant reeds reloads with them dormant and its settings as they
/// were; under the same water they sleep on, and they wake when it falls to them.
#[test]
fn dormant_reeds_survive_a_save_and_wake_after_it() {
    let mut world = lake();
    let mut flora = Flora::new(config());
    let after = flora.config.species(REED).rootstock_after_s;
    set_level(&mut world, High);
    for x in 2..=5 {
        seed(&mut flora, &world, REED, x);
    }
    for _ in 0..steps(1.5 * after) {
        flora.step(&mut world);
    }
    for x in [4, 5] {
        assert!(alive(&flora, x).cured, "fixture: x {x} asleep under deep water");
    }
    let bytes = crate::snapshot::encode(&flora);
    let mut loaded = crate::snapshot::decode_in_world(&bytes, &world).expect("the save loads");
    assert_eq!(loaded.stands, flora.stands, "every stand as it was saved");
    let (a, b) = (loaded.config.species(REED), flora.config.species(REED));
    assert_eq!(
        (a.rootstock_after_s, a.rootstock_depth_m, a.cure_shed, a.cure_upkeep),
        (b.rootstock_after_s, b.rootstock_depth_m, b.cure_shed, b.cure_upkeep),
        "the rootstock settings are saved"
    );
    // Under the same deep water they sleep on.
    for _ in 0..3 {
        loaded.step(&mut world);
    }
    for x in [4, 5] {
        let s = alive(&loaded, x);
        assert!(s.cured && s.foliage == 0.0, "x {x} sleeps on after the load: {s:?}");
    }
    // The water falls to them: they wake; the shelf runs dry and dies back after its hold.
    set_level(&mut world, Low);
    loaded.step(&mut world);
    for x in [4, 5] {
        let s = alive(&loaded, x);
        assert!(!s.cured && s.foliage > 0.0, "x {x} wakes after the load: {s:?}");
    }
    for _ in 0..steps(1.5 * after) {
        loaded.step(&mut world);
    }
    let shelf = alive(&loaded, 2);
    assert!(shelf.cured && shelf.foliage == 0.0, "the loaded shelf dies back: {shelf:?}");
    assert!(!alive(&loaded, 3).cured, "the margin stays green");
    // The lake returns: the shelf sprouts again.
    set_level(&mut world, High);
    loaded.step(&mut world);
    let back = alive(&loaded, 2);
    assert!(!back.cured && back.foliage > 0.0, "the shelf sprouts when the lake returns: {back:?}");
}

/// Runners on the real lake bed: a green donor's runner lays dormant rootstock on a bed
/// face outside the band (exposed shelf, or water too deep for shoots but within
/// `rootstock_depth_m`), and nothing past that depth or on dry land off the bed. The bed is
/// the one the layer builds from the world (no bed is handed to it).
#[test]
fn runners_lay_rootstock_on_the_real_lake_bed_only() {
    // `donor`'s runner at `level`, with `blocked` held by another reed so the runner has
    // one face to choose. The daughter, if any.
    let run = |world: &mut World, level: Level, donor: u32, blocked: u32| -> Option<Stand> {
        set_level(world, level);
        let mut c = config();
        c.species_mut(REED).clonal_share = 1.0;
        let package = crate::seeds::package_of(c.species(REED));
        let mut flora = Flora::new(c);
        seed(&mut flora, world, REED, donor);
        seed(&mut flora, world, REED, blocked);
        let i = flora.stands.iter().position(|s| s.site == site(donor)).unwrap();
        flora.stands[i].parcel = package;
        assert!(flora.lake_bed.is_none(), "the bed is not handed in");
        flora.tick = cubarium_voxel::ticks_at_least_one(1.0);
        crate::seeds::propagate(&mut flora, world, 1.0, 1, &Active::all());
        let born: Vec<Stand> = flora.stands.iter().copied().filter(|s| s.site != site(donor) && s.site != site(blocked)).collect();
        assert!(born.len() <= 1, "one runner: {born:?}");
        born.first().copied()
    };
    let sc = config().species(REED).clone();
    let laid_dormant = |d: Stand, x: u32| {
        assert_eq!(d.site, site(x));
        assert!(d.cured && d.foliage == 0.0, "x {x}: rootstock, no shoot: {d:?}");
        assert!(d.reserve > 0.0 && d.wood >= sc.alive_min, "x {x}: a living rootstock with a reserve: {d:?}");
    };
    let mut world = lake();
    // The exposed shelf at low water, beside the margin's donor.
    laid_dormant(run(&mut world, Low, 3, 4).expect("the exposed shelf takes rootstock"), 2);
    // Too deep for shoots, within the rootstock's depth.
    laid_dormant(run(&mut world, High, 3, 2).expect("0.75 m of water takes rootstock"), 4);
    // Past the rootstock's depth: nothing.
    assert_eq!(run(&mut world, High, 4, 3), None, "1 m of water is past the rootstock's 0.9 m");
    // Dry land off the bed beside a margin donor: nothing, though the same face on the bed
    // takes rootstock (the control: the face is reachable, only the bed decides).
    assert_eq!(run(&mut world, Mid, 2, 3), None, "no rootstock on dry land off the bed");
    let mut on_bed = lake_with(&[1]);
    laid_dormant(run(&mut on_bed, Mid, 2, 3).expect("control: the same face on the bed"), 1);
    // In the band a runner's daughter has shoots, as before.
    let green = run(&mut world, Mid, 3, 2).expect("x 4 at mid water is in the band");
    assert!(green.site == site(4) && !green.cured && green.foliage > 0.0, "{green:?}");
}

/// Over repeated falls and rises, with every green reed sending a runner every step, the
/// bed fills one stand per face: never two on a face, never one outside the land, a
/// dormant one born only where the table lays rootstock and a green one only in the band.
#[test]
fn repeated_falls_and_rises_fill_the_bed_once_and_lay_rootstock_only_on_it() {
    let mut world = lake();
    let mut c = config();
    c.species_mut(REED).clonal_share = 1.0;
    let package = crate::seeds::package_of(c.species(REED));
    let mut flora = Flora::new(c);
    set_level(&mut world, High);
    seed(&mut flora, &world, REED, 2);
    seed(&mut flora, &world, REED, 3);
    let (mut dormant_births, mut green_births) = (0, 0);
    for cycle in 0..3 {
        for level in [High, Mid, Low, Mid] {
            set_level(&mut world, level);
            for t in 0..12 {
                for s in flora.stands.iter_mut().filter(|s| !s.cured) {
                    s.parcel = package;
                }
                let before: Vec<Site> = flora.stands.iter().map(|s| s.site).collect();
                flora.step(&mut world);
                let at = format!("cycle {cycle} {level:?} tick {t}");
                let mut sites: Vec<Site> = flora.stands.iter().map(|s| s.site).collect();
                sites.sort_unstable_by_key(|s| (s.x, s.y, s.z));
                let n = sites.len();
                sites.dedup();
                assert_eq!(sites.len(), n, "{at}: one stand per face: {:?}", flora.stands);
                assert!(n <= FACE.len(), "{at}: no more stands than faces: {n}");
                for s in flora.stands.iter().filter(|s| !before.contains(&s.site)) {
                    let x = s.site.x;
                    assert_eq!(s.site, site(x), "{at}: born on a face of the land: {s:?}");
                    if s.cured {
                        assert!(rootstock_site(level, x), "{at}: rootstock laid on x {x}");
                        dormant_births += 1;
                    } else {
                        assert!(in_band(level, x), "{at}: shoots born out of the band on x {x}");
                        green_births += 1;
                    }
                }
            }
        }
    }
    assert!(dormant_births > 0 && green_births > 0, "runners ran: {dormant_births} dormant, {green_births} green");
}

/// Every other species as before: a stand without a rootstock that needs standing water
/// drowns in deep water and, on the dry shelf, earns nothing and spends its stores with
/// its shoots kept — no die-back, no dormancy.
#[test]
fn a_species_without_a_rootstock_still_drowns_and_starves_as_before() {
    const FROND: Species = Species::Umbrellafrond;
    let mut c = config();
    {
        let sc = c.species_mut(FROND);
        assert_eq!(sc.rootstock_after_s, 0.0, "fixture: no rootstock");
        assert_eq!(sc.cure_after_s, 0.0, "fixture: no curing of its own");
        sc.water_depth_min_m = 0.1;
        sc.drown_depth_m = 0.6;
        sc.propagule_rate = 0.0;
        sc.clonal_share = 0.0;
    }
    let mut world = lake();
    set_level(&mut world, High);
    let mut flora = Flora::new(c);
    seed(&mut flora, &world, FROND, 2);
    seed(&mut flora, &world, FROND, 4);
    flora.step(&mut world);
    let drowned: Vec<_> = flora.death_log().iter().map(|d| (d.site, d.cause)).collect();
    assert_eq!(drowned, vec![(site(4), DeathCause::Drowned)], "0.75 m drowns it");
    assert!(at(&flora, 4).is_none());
    // The shelf runs dry for three reed holds: green, shoots kept, stores spent.
    set_level(&mut world, Low);
    let s0 = alive(&flora, 2);
    let mut last = s0.wood + s0.foliage + s0.reserve;
    for t in 0..steps(3.0) {
        flora.step(&mut world);
        let s = alive(&flora, 2);
        assert!(!s.cured, "tick {t}: no dormancy without a rootstock: {s:?}");
        let total = s.wood + s.foliage + s.reserve;
        assert!(total < last, "tick {t}: no income on the dry shelf: {total} after {last}");
        last = total;
    }
    assert!(alive(&flora, 2).foliage > 0.5 * s0.foliage, "its shoots were not shed");
}


