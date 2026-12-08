//! BELLWING-DECLINE, the independent test pass: a bellwing's purposeful legs (a floater to a lone
//! female's patch, a resident home) get there over ordinary terrain, and a sip is booked as its
//! founder's nectar. Requirements from the brief and the design, not the code:
//!
//! - a bellwing flying a leg climbs over a ridge or a curb in its way rather than hovering
//!   against it until it starves;
//! - flight never passes through ground and keeps within the band above the surface below;
//! - a wall too tall for the band does not pin it in one spot forever;
//! - nectar it sips is counted as food it ate in the per-founder food record.
//!
//! Every number a test leans on is set here: the band (1.6 m), the leg's cruise height (a tenth
//! of the band, 0.16 m: under a one-voxel curb of 0.25 m), the terrain. The ground and ridge
//! heights the oracles use come from the fixture's own geometry, not from the flight code.

use crate::nesting::Patch;
use crate::{Actions, Fauna, FaunaConfig, Food, Founder, Pose, Scripted, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species};

const BW: Founder = Founder::Bellwing;
const V: f64 = 0.25;
const WIDTH: u32 = 64; // 16 m round the ring in x
const DEPTH: u32 = 8; // 2 m in z, wrapped (a torus, as the game world is: no strip edge to pin a body in a corner)
/// The ground's top: soil rows 1..=3, so the top of row 3, 1.0 m.
const GROUND_M: f64 = 1.0;
/// The band this pass sets (metres over the surface below).
const BAND: f64 = 1.6;
/// The leg's cruise height, a fraction of the band (0.16 m: under a one-voxel curb).
const CRUISE: f64 = 0.1;
/// The two ridges: one on each way round the ring, so every route to the far side crosses one.
const RIDGES: [std::ops::RangeInclusive<i64>; 2] = [24..=27, 56..=59];
/// Where the far side's patch is (column 42, x 10.625 m) and where a body starts on the near
/// side (column 12, x 3.125 m): 7.5 m the short way (over the ridge at 6..7 m), 8.5 m the long.
const FAR_COL: i64 = 42;
const NEAR_COL: i64 = 12;
const ROW_Z: f64 = 1.0;
const PATCH_R: f64 = 1.0;

fn col_x(col: i64) -> f64 {
    (col as f64 + 0.5) * V
}

/// A 64 × 24 × 8 torus at 0.25 m, soil rows 1..=3, and `ridge_rows` rows of soil on the ground
/// across every row z at the [`RIDGES`] columns (0: flat).
fn terrain(ridge_rows: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: WIDTH,
        height: 24,
        depth: DEPTH,
        voxel_m: V,
        topology: Topology::Torus,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..i64::from(WIDTH) {
            let ridge = RIDGES.iter().any(|r| r.contains(&x));
            let top = 3 + if ridge { ridge_rows } else { 0 };
            for y in 1..=top {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// The solid's top in column `col` (wrapped), from the fixture's geometry.
fn top_of(col: i64, ridge_rows: u32) -> f64 {
    let c = col.rem_euclid(i64::from(WIDTH));
    if RIDGES.iter().any(|r| r.contains(&c)) { GROUND_M + f64::from(ridge_rows) * V } else { GROUND_M }
}

/// The bellwing awake always, the nesting clock every tick, claims never lost, a resident flies
/// home; the band and the leg's cruise height as this pass sets them.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[BW.index()];
    p.active = crate::Activity::Always;
    p.flight.as_mut().expect("the bellwing flies").band_max_m = BAND;
    let mut t = p.nest.expect("the bellwing nests");
    t.step_s = DT;
    t.keep_units = 0.0;
    t.patch_grace_s = 1e9;
    t.stay_home = true;
    t.seek_m = 64.0;
    p.nest = Some(t);
    c.teachers.bellwing_cruise_altitude = CRUISE;
    c
}

fn bare_flora() -> Flora {
    let mut fc = FloraConfig::default();
    fc.groundcover_field = false;
    Flora::new(fc)
}

/// A bellwing of the given sex aloft at `pose`, on its heuristic.
fn aloft(fauna: &mut Fauna, world: &World, pose: Pose, female: bool) -> u64 {
    let id = fauna.view().ledger.births;
    assert!(fauna.apply(world, crate::Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::FULL }), "fixture: a bellwing aloft at {pose:?}");
    fauna.body_mut(id).nesting.female = Some(female);
    let t = fauna.config.teachers;
    assert!(fauna.set_controller(id, crate::heuristic(BW, t)));
    id
}

/// A lone female hovering still (a scripted hover) over the far side's patch, holding it.
fn lone_female(fauna: &mut Fauna, world: &World, male: Option<u64>) -> u64 {
    let f = aloft(fauna, world, Pose { x: col_x(FAR_COL), z: ROW_Z, heading_rad: 0.0, y_m: GROUND_M + 0.5 }, true);
    assert!(fauna.set_controller(f, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]).lifting(0.0))));
    fauna.body_mut(f).nesting.patch = Some(Patch { x_m: col_x(FAR_COL), z_m: ROW_Z, r_m: PATCH_R, low_s: 0.0, male, nest_at: None });
    f
}

/// The oracle every tick: the body's base is never under the solid top of any column its disc
/// (radius `r`) overlaps, and never more than the band over the solid top under its centre.
fn assert_in_air(fauna: &Fauna, id: u64, ridge_rows: u32, r: f64, tick: u64) {
    let a = fauna.animals().iter().find(|a| a.id == id).unwrap_or_else(|| panic!("body {id} lives at tick {tick}"));
    let (x, y) = (a.pose.x, a.pose.y_m);
    assert!(x.is_finite() && y.is_finite() && a.pose.z.is_finite(), "tick {tick}: a finite pose {:?}", a.pose);
    let lo = ((x - r) / V).floor() as i64;
    let hi = ((x + r) / V).floor() as i64;
    let floor = (lo..=hi)
        .filter(|&c| (c as f64) * V < x + r - 1e-9 && ((c + 1) as f64) * V > x - r + 1e-9)
        .map(|c| top_of(c, ridge_rows))
        .fold(f64::MIN, f64::max);
    assert!(y >= floor - 1e-9, "tick {tick}: body {id} inside the ground: base {y} under the solid top {floor} (x {x})");
    let under = top_of((x / V).floor() as i64, ridge_rows);
    assert!(y <= under + BAND + 1e-9, "tick {tick}: body {id} over its band: base {y}, surface below {under}, band {BAND} (x {x})");
}

fn level_dist(fauna: &Fauna, world: &World, id: u64, to: (f64, f64)) -> f64 {
    let a = fauna.animals().iter().find(|a| a.id == id).expect("lives");
    world.config().wrap_m().dist2((a.pose.x, a.pose.z), to).sqrt()
}

/// A generous bound on a leg of `dist_m` with up to two band-heights of climbing and descent:
/// three times the flight at cruise, plus 5 s, in ticks.
fn leg_ticks(fauna: &Fauna, dist_m: f64) -> u64 {
    let cruise = fauna.config().manifest(BW).cruise_m_per_s;
    let climb = fauna.config().founder(BW).flight.expect("flies").lift_speed_fraction * cruise;
    assert!(cruise > 0.0 && climb > 0.0, "fixture: it flies and climbs");
    let s = 3.0 * (dist_m / cruise + 2.0 * BAND / climb) + 5.0;
    (s / DT).ceil() as u64
}

fn span_r(fauna: &Fauna) -> f64 {
    0.5 * fauna.config().founder(BW).flight.expect("flies").span_m
}

/// A seatless male on the near side (aloft at `start_y`, or perched on the ground) and a lone
/// female's patch on the far side, `ridge_rows` of ridge on both ways round; stepped until he
/// takes her seat. The ticks it took.
fn floater_reaches(ridge_rows: u32, perched: bool, start_y: f64) -> Result<u64, String> {
    let world = terrain(ridge_rows);
    let mut flora = bare_flora();
    let mut fauna = Fauna::new(config());
    let m = if perched {
        let id = fauna.view().ledger.births;
        let site = Site { x: NEAR_COL as u32, y: 3, z: 4 };
        assert!(fauna.apply(&world, crate::Command::IntroduceFounderOnFace { site, founder: BW, stores: StartingStores::FULL, heading_rad: 0.0 }), "fixture: perched");
        fauna.body_mut(id).nesting.female = Some(false);
        let t = fauna.config.teachers;
        assert!(fauna.set_controller(id, crate::heuristic(BW, t)));
        let a = fauna.animals().iter().find(|a| a.id == id).copied().unwrap();
        assert!(a.mobility.perch.is_some() && (a.pose.y_m - GROUND_M).abs() < 1e-9, "fixture: he starts perched on the ground: {:?} {:?}", a.mobility.mode, a.pose);
        id
    } else {
        aloft(&mut fauna, &world, Pose { x: col_x(NEAR_COL), z: ROW_Z, heading_rad: 0.0, y_m: start_y }, false)
    };
    let f = lone_female(&mut fauna, &world, None);
    let r = span_r(&fauna);
    let cap = leg_ticks(&fauna, 7.5);
    for k in 0..cap {
        fauna.step_with(&world, &mut flora, 1);
        assert_in_air(&fauna, m, ridge_rows, r, k);
        let him = fauna.animals().iter().find(|a| a.id == m).copied().expect("he lives");
        if him.nesting.seat == Some(f) {
            return Ok(k);
        }
    }
    let him = fauna.animals().iter().find(|a| a.id == m).copied().unwrap();
    Err(format!(
        "no seat in {cap} ticks: at x {:.3} z {:.3} y {:.3}, {:.2} m from her patch, seek {:?}",
        him.pose.x,
        him.pose.z,
        him.pose.y_m,
        level_dist(&fauna, &world, m, (col_x(FAR_COL), ROW_Z)),
        him.nesting.seek
    ))
}

// ------------------------------------------------------------------ legs over terrain

/// Flat ground (no regression): from aloft and from a perch he reaches her patch and takes
/// the seat.
#[test]
fn indep_flat_ground_a_floater_reaches_a_lone_females_patch() {
    floater_reaches(0, false, GROUND_M + 0.3).unwrap_or_else(|e| panic!("aloft: {e}"));
    floater_reaches(0, true, GROUND_M).unwrap_or_else(|e| panic!("perched: {e}"));
}

/// (a) A ridge of 1.0 m (4 voxels) on both ways round: higher than his flying height (he
/// starts at 0.3 m and the leg cruises at 0.16 m) and well inside the band (1.6 m). He climbs
/// over it and takes the seat, never inside the ground or over his band.
#[test]
fn indep_a_floater_climbs_a_ridge_under_the_band_to_a_lone_females_patch() {
    floater_reaches(4, false, GROUND_M + 0.3).unwrap_or_else(|e| panic!("{e}"));
}

/// (a') A ridge of 1.5 m (6 voxels), still inside the band of 1.6 m: crossing needs his base
/// between 2.5 m and 2.6 m at both edges (the band over the low ground on the far side is
/// 1.0 + 1.6 = 2.6 m), so a leg that cruises over the ridge top at 2.5 + 0.16 = 2.66 m must
/// come down before it can leave it.
#[test]
fn indep_a_floater_crosses_a_ridge_just_inside_the_band_and_comes_down_off_it() {
    floater_reaches(6, false, GROUND_M + 0.3).unwrap_or_else(|e| panic!("{e}"));
}

/// (b) A one-voxel curb (0.25 m, over the leg's cruise height of 0.16 m) when he starts perched
/// on the ground: he gets off the ground, over it, and takes the seat.
#[test]
fn indep_a_perched_floater_gets_over_a_one_voxel_curb() {
    floater_reaches(1, true, GROUND_M).unwrap_or_else(|e| panic!("{e}"));
}

/// (c) Both residents of a held patch (the holder, by her own patch; her seated male, by the
/// claim map) start on the near side of a 1.0 m ridge and fly home: each gets inside the
/// patch's disc within the bound, never inside the ground or over the band. And on flat ground.
#[test]
fn indep_seated_residents_fly_home_over_a_ridge_and_on_flat_ground() {
    for ridge_rows in [4, 0] {
        let world = terrain(ridge_rows);
        let mut flora = bare_flora();
        let mut fauna = Fauna::new(config());
        let start = |dx: f64| Pose { x: col_x(NEAR_COL) + dx, z: ROW_Z, heading_rad: 0.0, y_m: GROUND_M + 0.3 };
        let f = aloft(&mut fauna, &world, start(0.0), true);
        let m = aloft(&mut fauna, &world, start(0.5), false);
        fauna.body_mut(f).nesting.patch = Some(Patch { x_m: col_x(FAR_COL), z_m: ROW_Z, r_m: PATCH_R, low_s: 0.0, male: Some(m), nest_at: None });
        fauna.body_mut(m).nesting.seat = Some(f);
        let r = span_r(&fauna);
        let cap = leg_ticks(&fauna, 7.5);
        let home = (col_x(FAR_COL), ROW_Z);
        let mut got = [None, None];
        for k in 0..cap {
            fauna.step_with(&world, &mut flora, 1);
            for (j, id) in [f, m].into_iter().enumerate() {
                assert_in_air(&fauna, id, ridge_rows, r, k);
                if got[j].is_none() && level_dist(&fauna, &world, id, home) <= PATCH_R {
                    got[j] = Some(k);
                }
            }
            if got.iter().all(Option::is_some) {
                break;
            }
        }
        let where_ = |id: u64| {
            let a = fauna.animals().iter().find(|a| a.id == id).copied().unwrap();
            format!("x {:.3} z {:.3} y {:.3}, {:.2} m from home", a.pose.x, a.pose.z, a.pose.y_m, level_dist(&fauna, &world, id, home))
        };
        assert!(got[0].is_some(), "ridge {ridge_rows} rows: the holder is not home in {cap} ticks: {}", where_(f));
        assert!(got[1].is_some(), "ridge {ridge_rows} rows: her male is not home in {cap} ticks: {}", where_(m));
        assert_eq!(fauna.animals().iter().find(|a| a.id == m).unwrap().nesting.seat, Some(f), "ridge {ridge_rows}: he still holds his seat");
    }
}

/// A wall too tall for the band (2.0 m, 8 voxels, over a band of 1.6 m) on both ways round:
/// he cannot reach her patch. Over 20 s he never ends inside the ground or over his band, and
/// he is not pinned in one spot: in each of the last two 5 s windows he flies at least one
/// voxel (0.25 m) of level path. No route is asked for.
#[test]
fn indep_a_wall_too_tall_for_the_band_does_not_pin_a_floater_in_one_spot() {
    const ROWS: u32 = 8;
    assert!(f64::from(ROWS) * V > BAND, "fixture: the wall is taller than the band");
    let world = terrain(ROWS);
    let mut flora = bare_flora();
    let mut fauna = Fauna::new(config());
    let m = aloft(&mut fauna, &world, Pose { x: col_x(NEAR_COL), z: ROW_Z, heading_rad: 0.0, y_m: GROUND_M + 0.3 }, false);
    let f = lone_female(&mut fauna, &world, None);
    let r = span_r(&fauna);
    let total = (20.0 / DT).round() as u64;
    let window = (5.0 / DT).round() as u64;
    let ring = world.config().wrap_m();
    let mut path = Vec::with_capacity(total as usize);
    let mut last = {
        let a = fauna.animals().iter().find(|a| a.id == m).unwrap();
        (a.pose.x, a.pose.z)
    };
    for k in 0..total {
        fauna.step_with(&world, &mut flora, 1);
        assert_in_air(&fauna, m, ROWS, r, k);
        let a = fauna.animals().iter().find(|a| a.id == m).copied().unwrap();
        let now = (a.pose.x, a.pose.z);
        path.push(ring.dist2(last, now).sqrt());
        last = now;
    }
    let him = fauna.animals().iter().find(|a| a.id == m).copied().unwrap();
    assert_ne!(him.nesting.seat, Some(f), "fixture: no way through the wall");
    for w in 0..2 {
        let end = path.len() - w * window as usize;
        let flown: f64 = path[end - window as usize..end].iter().sum();
        assert!(flown >= V, "window {w} from the end: he flew {flown:.4} m of level path in 5 s, pinned at x {:.3} z {:.3} y {:.3}", him.pose.x, him.pose.z, him.pose.y_m);
    }
}

// ------------------------------------------------------------------ nectar is booked as food

/// One bloomcrown on a flat plain, grown until it holds nectar; a bellwing hovering over its
/// head (a scripted hover), feeding or not. Returns the world, plants, fauna, the body and the
/// crown's site.
fn sip_scene(feeding: bool) -> (World, Flora, Fauna, u64, Site) {
    let mut world = terrain(0);
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    let wood = 0.23 * flora.config().species(Species::Bloomcrown).wood_max;
    let col = 12i64;
    assert!(flora.apply(&mut world, FloraCommand::Seed { x: col, z: 4, species: Species::Bloomcrown, wood }), "fixture: a crown");
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let (site, head) = {
        let fv = flora.view();
        let s = fv.stands.iter().find(|s| s.species == Species::Bloomcrown).expect("fixture: the crown");
        assert!(s.nectar > 0.0, "fixture: the crown holds nectar");
        let head = fv.profile_layers(s).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("a head");
        (s.site, head)
    };
    let mut c = FaunaConfig::default();
    c.founders[BW.index()].active = crate::Activity::Always;
    let mut fauna = Fauna::new(c);
    let id = fauna.view().ledger.births;
    let placed = (0..40).any(|k| {
        let pose = Pose { x: col_x(col), z: col_x(4), heading_rad: 0.0, y_m: (head + 1) as f64 * V + 0.02 + 0.01 * f64::from(k) };
        fauna.apply(&world, crate::Command::IntroduceAloft { pose, founder: BW, stores: StartingStores { body: 0.5, reserve: 0.0 } })
    });
    assert!(placed, "fixture: a bellwing over the crown");
    fauna.body_mut(id).nesting.female = Some(false);
    let feed = if feeding { 1.0 } else { 0.0 };
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed }]).lifting(0.0))));
    fauna.body_mut(id).eating = feeding;
    (world, flora, fauna, id, site)
}

fn crown_nectar(flora: &Flora, site: Site) -> f64 {
    flora.view().stands.iter().find(|s| s.site == site).map_or(0.0, |s| s.nectar)
}

/// Run `ticks`; the crown's nectar falls only by sips (no plant step runs). Returns (sips seen as
/// falls in the crown's nectar, the mass they took).
fn watch_crown(world: &World, flora: &mut Flora, fauna: &mut Fauna, site: Site, ticks: u64) -> (u64, f64) {
    let (mut n, mut mass) = (0u64, 0.0f64);
    let mut before = crown_nectar(flora, site);
    for k in 0..ticks {
        fauna.step_with(world, flora, 1);
        let now = crown_nectar(flora, site);
        assert!(now <= before + 1e-15, "fixture: tick {k}: the crown's nectar rose ({before} -> {now}) with no plant step");
        if now < before {
            n += 1;
            mass += before - now;
        }
        before = now;
    }
    (n, mass)
}

/// n sips at the crown (counted as falls of its nectar, the mass they took summed from the
/// plant's side) are booked as exactly n nectar bites and exactly that mass of nectar under
/// the bellwing's row of the per-founder food record, and under no other founder's row.
#[test]
fn indep_sips_book_exactly_the_nectar_taken_under_the_bellwings_food_record() {
    let (world, mut flora, mut fauna, _, site) = sip_scene(true);
    let l0 = fauna.view().ledger.clone();
    let (n, mass) = watch_crown(&world, &mut flora, &mut fauna, site, 200);
    assert!(n >= 2 && mass > 0.0, "fixture: it sipped more than once in 10 s ({n} sips, {mass})");
    let l = &fauna.view().ledger;
    let nectar = Food::Nectar.index();
    let booked = l.eaten_by_founder_food[BW.index()][nectar] - l0.eaten_by_founder_food[BW.index()][nectar];
    let bites = l.bites_by_founder_food[BW.index()][nectar] - l0.bites_by_founder_food[BW.index()][nectar];
    assert_eq!(bites, n, "one nectar bite a sip");
    assert!((booked - mass).abs() <= 1e-12 * mass.max(1e-30) + 1e-18, "the bellwing's nectar row holds what the crown lost: booked {booked}, taken {mass} over {n} sips");
    for other in Founder::ALL.into_iter().filter(|&o| o != BW) {
        assert_eq!(l.eaten_by_founder_food[other.index()][nectar], l0.eaten_by_founder_food[other.index()][nectar], "nothing booked as {other:?}'s nectar");
    }
}

/// No sips (the same body over the same crown, not feeding): the crown loses nothing and
/// nothing is booked as the bellwing's nectar.
#[test]
fn indep_no_sips_book_no_nectar() {
    let (world, mut flora, mut fauna, _, site) = sip_scene(false);
    let (n, mass) = watch_crown(&world, &mut flora, &mut fauna, site, 200);
    assert_eq!((n, mass), (0, 0.0), "fixture: no sip without feeding");
    let l = &fauna.view().ledger;
    assert_eq!(l.eaten_by_founder_food[BW.index()][Food::Nectar.index()], 0.0);
    assert_eq!(l.bites_by_founder_food[BW.index()][Food::Nectar.index()], 0);
}
