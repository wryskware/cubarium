//! BELLWING-LIFE, the independent test pass: the bellwing's hummingbird life against the
//! owner's requirements (`design/fauna.md`, "The bellwing", "Nothing leaves the world":
//! "Bellwing numbers", "Nothing
//! leaves the world", "Bellwings without a patch starve", "A patch has a male who also defends
//! it"). Every number a test leans on is set here; expectations are worked by hand from the
//! rules, never read off a run. Small worlds; a stepped run only where the rule lives in the
//! tick (territory, deaths, saves, determinism).

use std::collections::BTreeSet;

use crate::nesting::{self, Disc, NestState, Nesting, Patch, is_female};
use crate::{Actions, Animal, Command, Departure, Fauna, FaunaConfig, Founder, Pose, Scripted, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, CropPhase, Flora, FloraConfig, Site, Species};

const BW: Founder = Founder::Bellwing;
const V: f64 = 0.25;
/// The row every crown stands on (z 1.125 m); bodies fly at z 1.0 m.
const ROW: u32 = 4;
/// Where a body of the wrong sex for a case is put: 13 m, at least 4 m from every flower used.
const PARK_X: f64 = 13.0;

// ------------------------------------------------------------------ fixtures

/// A 64 × `height` × 8 ring at 0.25 m (16 m round), soil rows 1..=3, the day clock off.
fn plain(height: u32) -> World {
    let (width, depth) = (64u32, 8u32);
    let mut world = World::empty(VoxelConfig {
        width,
        height,
        depth,
        voxel_m: V,
        topology: Topology::Ring,
        seed: 11,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=3 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn crown_x(col: i64) -> f64 {
    (col as f64 + 0.5) * V
}

/// Bloomcrowns at columns `cols` on row 4, and with `host` a full vaulttree (a larva host of
/// the retired insect life) at column 50, grown until every crown holds nectar.
fn flowers(world: &mut World, cols: &[i64], host: bool) -> Flora {
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    let wood = 0.23 * flora.config().species(Species::Bloomcrown).wood_max;
    for &x in cols {
        assert!(flora.apply(world, FloraCommand::Seed { x, z: ROW, species: Species::Bloomcrown, wood }), "fixture: crown at {x}");
    }
    if host {
        let wood = flora.config().vaulttree.wood_max;
        let site = Site { x: 50, y: 3, z: ROW };
        assert!(flora.apply(world, FloraCommand::SeedOnFace { site, species: Species::Vaulttree, wood }), "fixture: a vaulttree host");
    }
    for _ in 0..60 {
        flora.step(world);
    }
    let fv = flora.view();
    let full = fv.stands.iter().filter(|s| s.species == Species::Bloomcrown && s.nectar > 0.0).count();
    assert_eq!(full, cols.len(), "fixture: every crown holds nectar");
    flora
}

/// The bellwing awake always, the nesting clock every tick, a claim of 4 units within 2 m that
/// is never lost, then `edit`.
fn config(edit: impl FnOnce(&mut Nesting)) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[BW.index()];
    p.active = crate::Activity::Always;
    let mut t = p.nest.expect("the bellwing nests");
    t.step_s = DT;
    t.patch_units = 4.0;
    t.patch_radius_m = 2.0;
    t.keep_units = 0.0;
    t.patch_grace_s = 1e9;
    edit(&mut t);
    p.nest = Some(t);
    c
}

fn aloft(x: f64) -> Pose {
    Pose { x, z: 1.0, heading_rad: 0.0, y_m: 2.0 }
}

/// A bellwing of the asked sex at `pose` with `stores`; bodies of the other sex made on the
/// way are parked (full) at [`PARK_X`]. Its id.
fn place(fauna: &mut Fauna, world: &World, pose: Pose, female: bool, stores: StartingStores) -> u64 {
    loop {
        let id = fauna.view().ledger.births;
        let ok = is_female(id) == female;
        let (p, s) = if ok { (pose, stores) } else { (aloft(PARK_X), StartingStores::FULL) };
        assert!(fauna.apply(world, Command::IntroduceAloft { pose: p, founder: BW, stores: s }), "fixture: a bellwing aloft at {p:?}");
        if ok {
            return id;
        }
    }
}

/// One nesting step on the layer as it stands; the fledglings it made.
fn nest_step(fauna: &mut Fauna, world: &World, flora: &mut Flora) -> Vec<Animal> {
    let view = world.view();
    fauna.lane(|cx| {
        let mut born = Vec::new();
        nesting::step(cx, &view, flora, &mut born);
        born
    })
}

fn find(fauna: &Fauna, id: u64) -> Option<Animal> {
    fauna.animals().iter().find(|a| a.id == id).copied()
}

fn body(fauna: &Fauna, id: u64) -> Animal {
    find(fauna, id).unwrap_or_else(|| panic!("body {id} lives"))
}

fn discs(fauna: &Fauna) -> Vec<Disc> {
    nesting::held_discs(fauna.animals().iter(), BW)
}

/// No two claims overlap (centres at least the sum of the radii apart, round the ring), and no
/// flower at `units` lies in two claims.
fn assert_apart(world: &World, held: &[Disc], units: &[(f64, f64)], what: &str) {
    let ring = world.config().wrap_m();
    for (i, a) in held.iter().enumerate() {
        for b in &held[i + 1..] {
            let d = ring.dist2((a.x_m, a.z_m), (b.x_m, b.z_m)).sqrt();
            assert!(d >= a.r_m + b.r_m - 1e-9, "{what}: claims of {} and {} overlap ({d} < {} + {})", a.owner, b.owner, a.r_m, b.r_m);
        }
    }
    for &(x, z) in units {
        let n = held.iter().filter(|d| ring.dist2((x, z), (d.x_m, d.z_m)) <= d.r_m * d.r_m).count();
        assert!(n <= 1, "{what}: the flower at x {x} lies in {n} claims");
    }
}

/// Every founder body handed its lineage's heuristic (what a driver does after a load).
fn drive(fauna: &mut Fauna) {
    let teachers = fauna.config.teachers;
    let bodies: Vec<(u64, Founder)> = fauna.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    for (id, f) in bodies {
        fauna.set_controller(id, crate::heuristic(f, teachers));
    }
}

/// Kill body `id` of starvation at the next tick: its structure under the floor, no reserve.
fn starve_now(fauna: &mut Fauna, id: u64) {
    let min = fauna.config().founder(BW).core.body_min;
    let mut b = fauna.body_mut(id);
    b.body = 0.5 * min;
    b.reserve = 0.0;
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-9 * want.abs().max(1e-12), "{what}: got {got}, want {want}");
}

// ------------------------------------------------------------------ 1. numbers follow patches

/// **Requirement 1.** A female over every crown of a row of `n` (crowns 0.5 m apart, a claim of
/// 3 units within 2 m). Worked by hand: the first female's claim reaches the 3rd unit (r ≈ 1.0
/// at the row's end, ≈ 0.52 inside it), and each accepted disc keeps the next ones off, so 6
/// crowns hold 2 claims and 12 hold 4. The test asks only that doubling the flowers about
/// doubles the claims (between 1.5× and 2.5×), and that none overlap. Then the floor: 3 crowns
/// under a claim of 4, a full female with a male beside her and nectar for days, stepped
/// 600 ticks with the male rule off: no claim, no brood, no egg.
#[test]
fn indep_patches_held_follow_the_flowering_units_and_too_few_units_breed_nothing() {
    let held = |n: i64| -> usize {
        let mut world = plain(14);
        let cols: Vec<i64> = (0..n).map(|k| 8 + 2 * k).collect();
        let mut flora = flowers(&mut world, &cols, false);
        let mut fauna = Fauna::new(config(|t| t.patch_units = 3.0));
        for &c in &cols {
            place(&mut fauna, &world, aloft(crown_x(c)), true, StartingStores::FULL);
        }
        for _ in 0..3 {
            nest_step(&mut fauna, &world, &mut flora);
        }
        let units: Vec<(f64, f64)> = cols.iter().map(|&c| (crown_x(c), crown_x(i64::from(ROW)))).collect();
        let d = discs(&fauna);
        assert_apart(&world, &d, &units, &format!("{n} crowns"));
        d.len()
    };
    let (one, two) = (held(6), held(12));
    assert!(one >= 2, "fixture: six crowns hold more than one claim ({one})");
    let ratio = two as f64 / one as f64;
    assert!((1.5..=2.5).contains(&ratio), "doubling the flowers about doubles the claims: {one} -> {two}");

    let mut world = plain(14);
    let mut flora = flowers(&mut world, &[8, 10, 12], false);
    let mut fauna = Fauna::new(config(|t| {
        t.patch_units = 4.0;
        t.brood_needs_male = false;
        t.egg_fraction = 0.05;
        t.lay_wait_s = 0.0;
    }));
    let her = place(&mut fauna, &world, aloft(crown_x(10)), true, StartingStores::FULL);
    place(&mut fauna, &world, aloft(crown_x(10)), false, StartingStores::FULL);
    fauna.prepare_routes(&world.view(), 1);
    drive(&mut fauna);
    for _ in 0..600 {
        fauna.step_with(&world, &mut flora, 1);
    }
    let books = fauna.view().ledger.nesting;
    assert_eq!((books.claims, books.broods, books.eggs), (0, 0, 0), "too few units: no claim, no brood: {books:?}");
    if let Some(a) = find(&fauna, her) {
        assert!(a.nesting.patch.is_none() && a.nesting.nest.is_none());
    }
}

// ------------------------------------------------------------------ 2. claims never overlap

/// **Requirement 2.** Twelve females, one over each of twelve crowns (a claim of 3 units),
/// with fixed ids handed to the positions in three orders (ids rising along the row, falling,
/// and shuffled), each arriving all at once and one at a time (a nesting step after each):
/// claims never overlap and no flower is in two, and every case leaves some female without a
/// claim (so the rule was tested). The same ids at the same positions put into the layer in
/// the reverse order hold exactly the same claims.
#[test]
fn indep_claims_never_overlap_in_any_arrival_order_and_ignore_insertion_order() {
    let cols: Vec<i64> = (0..12).map(|k| 8 + 2 * k).collect();
    let template = {
        let world = plain(14);
        let mut f = Fauna::new(config(|_| {}));
        let id = place(&mut f, &world, aloft(2.0), true, StartingStores::FULL);
        body(&f, id)
    };
    let fem: Vec<u64> = (1000u64..).filter(|&i| is_female(i)).take(12).collect();
    let units: Vec<(f64, f64)> = cols.iter().map(|&c| (crown_x(c), crown_x(i64::from(ROW)))).collect();
    let run = |pos_of: &[usize], insert_reversed: bool, one_at_a_time: bool| -> Vec<(u64, Patch)> {
        let mut world = plain(14);
        let mut flora = flowers(&mut world, &cols, false);
        let mut fauna = Fauna::new(config(|t| t.patch_units = 3.0));
        let mut bodies: Vec<Animal> = (0..12)
            .map(|k| {
                let mut a = template;
                a.id = fem[k];
                a.pose.x = crown_x(cols[pos_of[k]]);
                a.pose.z = 1.0;
                a.nesting = NestState::default();
                a
            })
            .collect();
        if insert_reversed {
            bodies.reverse();
        }
        for a in bodies {
            fauna.insert_body(a);
            if one_at_a_time {
                nest_step(&mut fauna, &world, &mut flora);
            }
        }
        for _ in 0..3 {
            nest_step(&mut fauna, &world, &mut flora);
        }
        let held = discs(&fauna);
        let what = format!("order {pos_of:?}, one at a time {one_at_a_time}");
        assert_apart(&world, &held, &units, &what);
        assert!(!held.is_empty() && held.len() < 12, "fixture ({what}): some claims, and some females left out ({})", held.len());
        fem.iter().filter_map(|&id| body(&fauna, id).nesting.patch.map(|p| (id, p))).collect()
    };
    let rising: Vec<usize> = (0..12).collect();
    let falling: Vec<usize> = (0..12).rev().collect();
    let shuffled = vec![5, 0, 9, 3, 11, 1, 7, 2, 10, 4, 8, 6];
    for order in [&rising, &falling, &shuffled] {
        for one_at_a_time in [false, true] {
            run(order, false, one_at_a_time);
        }
    }
    let stored = run(&shuffled, false, false);
    let reversed = run(&shuffled, true, false);
    assert_eq!(stored, reversed, "the same ids at the same places hold the same claims whatever order they were put in");
}

// ------------------------------------------------------------------ 3. the brood's matter

/// The brood scene: four crowns (columns 8..=14), a full female and a male over their middle,
/// eggs of 0.05 and fledglings of 0.1 of `body_max`, a short incubation and nestling time.
fn brood_scene(starve_s: f64) -> (World, Flora, Fauna, u64) {
    let mut world = plain(14);
    let flora = flowers(&mut world, &[8, 10, 12, 14], false);
    let mut fauna = Fauna::new(config(|t| {
        t.brood_needs_male = true;
        t.egg_fraction = 0.05;
        t.fledge_fraction = 0.1;
        t.fledge_body_share = 0.85;
        t.brood_well_fed = 2;
        t.brood_lean = 1;
        t.lay_wait_s = 1e9;
        t.feed_floor = 0.25;
        t.feed_short_share = 0.25;
        t.incubation_s = 5.0 * DT;
        t.nestling_s = 20.0 * DT;
        t.brood_interval_s = 1e9;
        t.brood_starve_s = starve_s;
    }));
    let mid = 0.5 * (crown_x(8) + crown_x(14));
    let her = place(&mut fauna, &world, aloft(mid), true, StartingStores::FULL);
    place(&mut fauna, &world, aloft(mid), false, StartingStores::FULL);
    (world, flora, fauna, her)
}

/// **Requirement 3.** By hand: her full reserve is 0.3 `body_max`, her floor a quarter of it
/// (0.075), so she affords 4.5 eggs of 0.05 and lays the well-fed brood of 2 (0.1 `body_max`
/// from her reserve). Laying and every feeding step move matter inside her stored totals
/// (nest included), so they never change; the two fledglings are 0.1 `body_max` each (the nest's
/// target, 2 × 0.1), and mother plus young hold exactly what she held before laying. A brood
/// left unfed (her reserve emptied after the hatch) fails after its starve time: no young,
/// and its whole matter goes to the plants' litter and leaves her.
#[test]
fn indep_a_brood_is_paid_by_its_mother_and_its_matter_ends_in_young_or_litter() {
    // Fed to fledging.
    let (world, mut flora, mut fauna, her) = brood_scene(1e9);
    let bm = fauna.config().founder(BW).core.body_max;
    let m0 = body(&fauna, her).stored_organic();
    let mut steps = 0;
    while body(&fauna, her).nesting.nest.is_none() {
        assert!(steps < 5, "fixture: she lays within five steps");
        nest_step(&mut fauna, &world, &mut flora);
        steps += 1;
    }
    let nest = body(&fauna, her).nesting.nest.unwrap();
    assert_eq!(nest.count, 2, "a full reserve lays the well-fed brood");
    close(nest.organic, 2.0 * 0.05 * bm, "the eggs' matter");
    close(body(&fauna, her).stored_organic(), m0, "laying moves her matter");
    let mut young: Vec<Animal> = Vec::new();
    for k in 0..400 {
        young.extend(nest_step(&mut fauna, &world, &mut flora));
        let held = body(&fauna, her).stored_organic() + young.iter().map(Animal::stored_organic).sum::<f64>();
        close(held, m0, &format!("mother and brood at step {k}"));
        if !young.is_empty() {
            break;
        }
    }
    assert_eq!(young.len(), 2, "the brood fledges, two young");
    for y in &young {
        close(y.stored_organic(), 0.1 * bm, "a fledgling's matter");
        assert_eq!(y.founder, Some(BW));
        assert_eq!(y.nesting.fledged.map(|f| f.0), Some(her), "a fledgling knows its mother");
    }
    assert!(body(&fauna, her).nesting.nest.is_none(), "the nest is empty after fledging");
    let books = fauna.view().ledger.nesting;
    assert_eq!((books.broods, books.eggs, books.fledged), (1, 2, 2), "{books:?}");

    // Unfed, it fails to the litter.
    let (world, mut flora, mut fauna, her) = brood_scene(10.0 * DT);
    let mut steps = 0;
    while !body(&fauna, her).nesting.nest.is_some_and(|n| n.hatched) {
        assert!(steps < 40, "fixture: the eggs hatch");
        nest_step(&mut fauna, &world, &mut flora);
        steps += 1;
    }
    fauna.body_mut(her).reserve = 0.0;
    let m1 = body(&fauna, her).stored_organic();
    let lost = body(&fauna, her).nesting.nest.unwrap().organic;
    let litter0 = flora.view().organic();
    let mut young = Vec::new();
    let mut steps = 0;
    while body(&fauna, her).nesting.nest.is_some() {
        assert!(steps < 40, "an unfed brood fails within its starve time");
        young.extend(nest_step(&mut fauna, &world, &mut flora));
        steps += 1;
    }
    assert!(young.is_empty(), "a failed brood fledges nobody");
    close(flora.view().organic() - litter0, lost, "the failed brood's matter in the plants' litter");
    close(body(&fauna, her).stored_organic(), m1 - lost, "and out of her");
    let books = fauna.view().ledger.nesting;
    assert_eq!((books.failed_unfed, books.young_lost, books.fledged), (1, 2, 0), "{books:?}");
}

// ------------------------------------------------------------------ 4. the pair's seats

/// **Requirement 4.** Two patches, A (columns 8..=14) and B (28..=34), each claimed by a full
/// female; two males in A. One male a patch: exactly one takes A's seat, the other stays a
/// floater; with `brood_needs_male` A's female lays and B's lone female does not. A male never
/// holds two patches: A's male moved into B (whose seat is free) still sits only in A. When
/// A's male starves, his seat reopens to the floater male; when A's female starves (her nest
/// failing with her), her male is no longer seated with her and the floater female at her
/// flowers claims them. With the male rule off, a lone female lays.
#[test]
fn indep_a_dead_residents_seat_reopens_to_a_floater_and_a_male_holds_one_patch() {
    let mut world = plain(14);
    let mut flora = flowers(&mut world, &[8, 10, 12, 14, 28, 30, 32, 34], false);
    let mut fauna = Fauna::new(config(|t| {
        t.brood_needs_male = true;
        t.egg_fraction = 0.05;
        t.lay_wait_s = 1e9;
        t.incubation_s = 1e9;
        t.brood_interval_s = 1e9;
    }));
    let (mid_a, mid_b) = (0.5 * (crown_x(8) + crown_x(14)), 0.5 * (crown_x(28) + crown_x(34)));
    let fa = place(&mut fauna, &world, aloft(mid_a), true, StartingStores::FULL);
    let fb = place(&mut fauna, &world, aloft(mid_b), true, StartingStores::FULL);
    let m1 = place(&mut fauna, &world, aloft(mid_a), false, StartingStores::FULL);
    let m2 = place(&mut fauna, &world, aloft(mid_a + 0.2), false, StartingStores::FULL);
    let ff = place(&mut fauna, &world, aloft(mid_a + 0.1), true, StartingStores::FULL);
    for _ in 0..3 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    assert!(body(&fauna, fa).nesting.patch.is_some() && body(&fauna, fb).nesting.patch.is_some(), "fixture: both patches held");
    assert!(body(&fauna, ff).nesting.patch.is_none(), "a female inside a held patch claims nothing");
    let seated: Vec<u64> = [m1, m2].into_iter().filter(|&m| body(&fauna, m).nesting.seat == Some(fa)).collect();
    assert_eq!(seated.len(), 1, "one male a patch");
    let (sat, other) = (seated[0], if seated[0] == m1 { m2 } else { m1 });
    assert_eq!(body(&fauna, fa).nesting.patch.unwrap().male, Some(sat), "her patch names him");
    assert_eq!(body(&fauna, other).nesting.seat, None, "the second male is a floater");
    assert!(body(&fauna, fa).nesting.nest.is_some(), "with her male seated she lays");
    assert!(body(&fauna, fb).nesting.nest.is_none(), "a lone holder starts no brood with the male rule on");

    fauna.body_mut(sat).pose.x = mid_b;
    for _ in 0..3 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    let (pa, pb) = (body(&fauna, fa).nesting.patch.unwrap(), body(&fauna, fb).nesting.patch.unwrap());
    assert!(!(pa.male == Some(sat) && pb.male == Some(sat)), "a male never holds two patches: {pa:?} {pb:?}");
    let his = body(&fauna, sat).nesting.seat;
    assert!(his.is_some_and(|f| body(&fauna, f).nesting.patch.unwrap().male == Some(sat)), "his seat and her patch agree");
    fauna.body_mut(sat).pose.x = mid_a;

    // A's male starves: the seat reopens to the floater male.
    let starved0 = fauna.view().ledger.departed_founder(BW, Departure::Starved);
    starve_now(&mut fauna, sat);
    fauna.step_with(&world, &mut flora, 1);
    assert!(find(&fauna, sat).is_none(), "fixture: the male died");
    assert_eq!(fauna.view().ledger.departed_founder(BW, Departure::Starved), starved0 + 1);
    assert_eq!(fauna.view().ledger.nesting.resident_starved, 1, "a resident's death is booked as one");
    for _ in 0..3 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    if his == Some(fa) {
        assert_eq!(body(&fauna, other).nesting.seat, Some(fa), "the dead male's seat goes to the floater male");
        assert_eq!(body(&fauna, fa).nesting.patch.unwrap().male, Some(other));
    }

    // A's female starves with her eggs: they fail, her male is free, the floater female claims.
    let nest = body(&fauna, fa).nesting.nest.expect("fixture: she has her eggs");
    starve_now(&mut fauna, fa);
    fauna.step_with(&world, &mut flora, 1);
    assert!(find(&fauna, fa).is_none(), "fixture: the female died");
    let books = fauna.view().ledger.nesting;
    assert_eq!((books.failed_mother, books.young_lost), (1, u64::from(nest.count)), "her nest failed with her: {books:?}");
    for _ in 0..3 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    assert_ne!(body(&fauna, other).nesting.seat, Some(fa), "no seat with a dead female");
    assert!(body(&fauna, ff).nesting.patch.is_some(), "the dead female's flowers reopen to the floater female");
    let units: Vec<(f64, f64)> = [8, 10, 12, 14, 28, 30, 32, 34].iter().map(|&c| (crown_x(c), crown_x(i64::from(ROW)))).collect();
    assert_apart(&world, &discs(&fauna), &units, "after the deaths");

    // The male rule off: a lone female lays.
    let mut world = plain(14);
    let mut flora = flowers(&mut world, &[8, 10, 12, 14], false);
    let mut fauna = Fauna::new(config(|t| {
        t.brood_needs_male = false;
        t.egg_fraction = 0.05;
        t.lay_wait_s = 1e9;
        t.incubation_s = 1e9;
    }));
    let lone = place(&mut fauna, &world, aloft(mid_a), true, StartingStores::FULL);
    for _ in 0..3 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    assert!(body(&fauna, lone).nesting.patch.is_some_and(|p| p.male.is_none()), "fixture: she holds alone");
    assert!(body(&fauna, lone).nesting.nest.is_some(), "with the male rule off a lone holder lays");
}

// ------------------------------------------------------------------ 5/6/7. floaters starve

/// A female floater held over a crown, feeding, at `float_col`; a holder pair feeding over
/// crowns 12 and 14 of their patch (columns 8..=14, hand-set, both seats taken); `extra` adds
/// one unclaimed crown at column 40 (7 m from the patch). The floater starts just over the
/// floor with no reserve; maintenance is 5e-4 a second, so she starves in minutes unfed.
/// Returns the floater, the holder and her male.
fn floater_scene(extra: bool, float_col: i64) -> (World, Flora, Fauna, u64, u64, u64) {
    let mut world = plain(14);
    let mut cols = vec![8, 10, 12, 14];
    if extra {
        cols.push(40);
    }
    let flora = flowers(&mut world, &cols, false);
    let mut c = config(|t| {
        t.chase_sense_m = 20.0;
        t.chase_s = 3.0;
        t.shun_s = 2.0;
        t.egg_fraction = 1.0e6; // no brood in this scene: an egg no reserve can pay for (0 is outside the range)
    });
    c.founders[BW.index()].core.maintenance_per_s = 5e-4;
    let mut fauna = Fauna::new(c);
    let tops: Vec<(i64, Pose)> = {
        let fv = flora.view();
        cols.iter()
            .map(|&col| {
                let s = fv.stands.iter().find(|s| i64::from(s.site.x) == col).expect("fixture: the crown");
                let head = fv.profile_layers(s).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("a head");
                (col, Pose { x: crown_x(col), z: crown_x(i64::from(ROW)), heading_rad: 0.0, y_m: (head + 1) as f64 * V + 0.02 })
            })
            .collect()
    };
    let over = |col: i64| -> Pose { tops.iter().find(|t| t.0 == col).expect("fixture: a crown there").1 };
    let placed = |fauna: &mut Fauna, col: i64, female: bool, stores: StartingStores| -> u64 {
        loop {
            let id = fauna.view().ledger.births;
            let ok = is_female(id) == female;
            let got = (0..40).any(|k| {
                let mut p = over(col);
                p.y_m += 0.01 * f64::from(k);
                let (p, s) = if ok { (p, stores) } else { (aloft(PARK_X), StartingStores::FULL) };
                fauna.apply(&world, Command::IntroduceAloft { pose: p, founder: BW, stores: s })
            });
            assert!(got, "fixture: a bellwing over crown {col}");
            if ok {
                return id;
            }
        }
    };
    let holder = placed(&mut fauna, 12, true, StartingStores::FULL);
    let male = placed(&mut fauna, 14, false, StartingStores::FULL);
    let floater = placed(&mut fauna, float_col, true, StartingStores { body: 0.12, reserve: 0.0 });
    for id in [floater, holder, male] {
        assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]).lifting(0.0))));
        fauna.body_mut(id).eating = true;
    }
    let centre = 0.5 * (crown_x(8) + crown_x(14));
    fauna.body_mut(holder).nesting.patch = Some(Patch { x_m: centre, z_m: crown_x(i64::from(ROW)), r_m: 1.5, low_s: 0.0, male: Some(male), nest_at: None });
    fauna.body_mut(male).nesting.seat = Some(holder);
    (world, flora, fauna, floater, holder, male)
}

/// **Requirements 5, 6 and 7.** At claimed flowers with both residents present the floater is
/// chased, shuns the patch for exactly `shun_s` (2 s, 40 ticks: no chase while it shuns, its
/// sips passed up), is chased again after, and dies of starvation, booked as a starved floater
/// and nothing else, while both residents live. The same floater over one unclaimed crown
/// added 7 m off lives as long and longer.
#[test]
fn indep_a_floater_at_claimed_flowers_starves_and_one_at_a_free_crown_lives() {
    const CAP: u64 = 12_000;
    let (world, mut flora, mut fauna, floater, holder, male) = floater_scene(false, 8);
    let shun_ticks = cubarium_voxel::ticks_at_least_one(2.0);
    let mut first: Option<(u64, u64, u64)> = None;
    let mut again: Option<u64> = None;
    let mut died = None;
    for _ in 0..CAP {
        fauna.step_with(&world, &mut flora, 1);
        let now = fauna.tick;
        let chases = fauna.view().ledger.nesting.chases;
        let Some(f) = find(&fauna, floater) else {
            died = Some(now);
            break;
        };
        let seen = first;
        match seen {
            None if chases >= 1 => {
                let (h, until) = f.nesting.shun.expect("a chased intruder shuns the patch");
                assert_eq!(h, holder, "it shuns the holder's patch");
                first = Some((now, until, chases));
            }
            Some((_, until, c0)) if now + 1 < until => assert_eq!(chases, c0, "no chase while it shuns (tick {now}, until {until})"),
            Some((_, until, c0)) if now > until && again.is_none() && chases > c0 => again = Some(now),
            _ => {}
        }
    }
    let (t0, until, _) = first.expect("the floater is chased at the held flowers");
    assert!(until.abs_diff(t0) <= shun_ticks + 1 && until + 1 >= t0 + shun_ticks, "the shun lasts shun_s: chased at {t0}, shuns until {until}, {shun_ticks} ticks");
    let books = fauna.view().ledger.nesting;
    assert!(books.sips_shunned >= 1, "its sips are passed up while it shuns: {books:?}");
    assert!(again.is_some(), "after the shun it is chased again");
    let died = died.expect("the floater starves at claimed flowers");
    let l = &fauna.view().ledger;
    assert_eq!(l.departed_founder(BW, Departure::Starved), 1, "it starved");
    for cause in Departure::ALL.into_iter().filter(|&c| c != Departure::Starved) {
        assert_eq!(l.departed_founder(BW, cause), 0, "no bellwing left by {}", cause.name());
    }
    assert_eq!((l.nesting.floater_starved, l.nesting.resident_starved), (1, 0));
    assert!(find(&fauna, holder).is_some() && find(&fauna, male).is_some(), "both residents live");

    let (world, mut flora, mut fauna, floater, _, _) = floater_scene(true, 40);
    for _ in 0..died + 200 {
        fauna.step_with(&world, &mut flora, 1);
    }
    assert!(find(&fauna, floater).is_some(), "with one unclaimed crown the floater outlives the starved one ({} ticks)", died + 200);
    assert_eq!(fauna.view().ledger.departed_founder(BW, Departure::Starved), 0);
}

// ------------------------------------------------------------------ the stepped scene

/// Eight crowns (columns 8..=22) and a full vaulttree host at 50; females at crowns 10 and 20
/// with a male each (claims of 4, about 1 m, 2.5 m apart), a hungry floater of each sex between
/// the patches, every body on its heuristic. Short eggs (3 s) and nestlings (6 s), so a brood
/// fledges in about 9 s; chases sensed across the world; a shun of 5 s.
struct Scene {
    w: World,
    flora: Flora,
    f: Fauna,
    fa: u64,
    fb: u64,
    ff: u64,
}

fn scene() -> Scene {
    let mut w = plain(40);
    let cols: Vec<i64> = (0..8).map(|k| 8 + 2 * k).collect();
    let flora = flowers(&mut w, &cols, true);
    let mut f = Fauna::new(config(|t| {
        t.incubation_s = 3.0;
        t.nestling_s = 6.0;
        t.egg_fraction = 0.05;
        t.fledge_fraction = 0.1;
        t.brood_well_fed = 2;
        t.brood_lean = 1;
        t.lay_wait_s = 1e9;
        t.brood_interval_s = 1e9;
        t.brood_starve_s = 1e9;
        t.feed_floor = 0.25;
        t.chase_sense_m = 20.0;
        t.shun_s = 5.0;
        t.young_grace_s = 2.0;
        t.brood_needs_male = true;
    }));
    let between = 0.5 * (crown_x(14) + crown_x(16));
    let fa = place(&mut f, &w, aloft(crown_x(10)), true, StartingStores::FULL);
    let fb = place(&mut f, &w, aloft(crown_x(20)), true, StartingStores::FULL);
    place(&mut f, &w, aloft(crown_x(10)), false, StartingStores::FULL);
    place(&mut f, &w, aloft(crown_x(20)), false, StartingStores::FULL);
    let ff = place(&mut f, &w, aloft(between), true, StartingStores::HUNGRY);
    place(&mut f, &w, aloft(between), false, StartingStores::HUNGRY);
    f.prepare_routes(&w.view(), 1);
    drive(&mut f);
    Scene { w, flora, f, fa, fb, ff }
}

/// One tick in the schedule's order: water, the plant clock, the animals.
fn tick(s: &mut Scene) {
    s.w.step();
    s.flora.step_clocked(&mut s.w, 1);
    s.f.step_with(&s.w, &mut s.flora, 1);
}

fn bellwings(f: &Fauna) -> BTreeSet<u64> {
    f.animals().iter().filter(|a| a.founder == Some(BW)).map(|a| a.id).collect()
}

fn deaths(f: &Fauna) -> u64 {
    let l = &f.view().ledger;
    Departure::ALL.into_iter().filter(|c| c.is_death()).map(|c| l.departed_founder(BW, c)).sum()
}

/// **Requirements 7, 8 and 11.** The scene stepped 400 ticks, its female A starved at tick 150
/// with nestlings in her nest. Every tick, every bellwing that stopped existing is a death with
/// a cause, never a removal or a dispersal. Through the run (with a host present and young
/// fledged) no bellwing egg, clutch or larva exists and no bellwing bites a leaf. A's brood
/// fails with her. Run twice from the same seed, the two layers agree body for body, and the
/// run did hold chases, broods and fledglings.
#[test]
fn indep_a_stepped_run_loses_no_bellwing_silently_lays_no_larva_and_repeats_exactly() {
    let run = || {
        let mut s = scene();
        let mut gone_total = 0;
        for t in 0..400 {
            if t == 150 {
                assert!(body(&s.f, s.fa).nesting.nest.is_some_and(|n| n.hatched), "fixture: A has nestlings at tick 150");
                starve_now(&mut s.f, s.fa);
            }
            let (before, d0) = (bellwings(&s.f), deaths(&s.f));
            let removed0 = s.f.view().ledger.departed_founder(BW, Departure::Removed);
            let dispersed0 = s.f.view().ledger.departed_founder(BW, Departure::Dispersed);
            tick(&mut s);
            let after = bellwings(&s.f);
            let gone = before.difference(&after).count() as u64;
            assert_eq!(gone, deaths(&s.f) - d0, "tick {t}: every bellwing gone is a death with a cause");
            assert_eq!(s.f.view().ledger.departed_founder(BW, Departure::Removed), removed0, "tick {t}: no bellwing removed");
            assert_eq!(s.f.view().ledger.departed_founder(BW, Departure::Dispersed), dispersed0, "tick {t}: no bellwing dispersed");
            gone_total += gone;
        }
        assert!(gone_total >= 1, "fixture: A died");
        s
    };
    let a = run();
    let v = a.f.view();
    let books = v.ledger.nesting;
    assert!(books.broods >= 2 && books.fledged >= 1 && books.chases >= 1, "fixture: broods, fledglings and chases in the run: {books:?}");
    assert_eq!(books.failed_mother, 1, "A's brood failed with her");
    assert!(v.larvae.is_empty(), "no larva in the field");
    assert!(v.clutches.iter().all(|c| c.lineage != BW), "no bellwing clutch");
    assert_eq!(v.ledger.larva.eggs_laid, 0, "no egg laid on a host");
    assert!(v.ledger.foliage_bites_by_founder_plant[BW.index()].iter().all(|&n| n == 0), "no bellwing, young or old, bit a leaf");

    let b = run();
    assert_eq!(b.f.tick, a.f.tick);
    let (xs, ys) = (a.f.animals(), b.f.animals());
    assert_eq!(xs.len(), ys.len(), "the same bodies");
    for (x, y) in xs.iter().zip(ys) {
        assert_eq!(x, y, "body {} differs between two runs of one seed", x.id);
    }
    assert_eq!(a.f.view().ledger.nesting, b.f.view().ledger.nesting);
}

// ------------------------------------------------------------------ 9. saves

/// The nesting state of two bodies is the same: every id, tick, count and flag exactly, every
/// float within 1e-9 of its size.
fn same_nesting(x: &NestState, y: &NestState, what: &str) {
    let f = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-12);
    let patch = match (x.patch, y.patch) {
        (Some(p), Some(q)) => p.male == q.male && f(p.x_m, q.x_m) && f(p.z_m, q.z_m) && f(p.r_m, q.r_m) && f(p.low_s, q.low_s),
        (None, None) => true,
        _ => false,
    };
    let nest = match (x.nest, y.nest) {
        (Some(n), Some(m)) => {
            n.site == m.site && n.count == m.count && n.hatched == m.hatched && f(n.organic, m.organic) && f(n.age_s, m.age_s) && f(n.unfed_s, m.unfed_s)
        }
        (None, None) => true,
        _ => false,
    };
    let ids = x.last_brood_tick == y.last_brood_tick && x.shun == y.shun && x.fledged == y.fledged && x.seat == y.seat;
    assert!(patch && nest && ids && f(x.wait_s, y.wait_s), "{what}: {x:?} against {y:?}");
}

/// **Requirement 9.** The scene stepped 120 ticks (both patches held and seated, a brood in a
/// nest), the hungry female floater given a shun on A's patch ending 150 ticks on; saved as
/// the three layers. A 102-schema fauna save is refused. Loaded (routes prepared, bodies
/// driven again) its nesting state equals the saved one, and stepped 200 ticks beside the run
/// never saved (past the shun's end and the fledging) the two hold the same bodies with the
/// same holders, seats, nests and shun timers, and the same nesting books.
#[test]
fn indep_a_save_mid_brood_and_mid_claim_continues_as_the_unsaved_run() {
    let mut s = scene();
    for _ in 0..120 {
        tick(&mut s);
    }
    let (a, b) = (body(&s.f, s.fa), body(&s.f, s.fb));
    assert!(a.nesting.patch.is_some_and(|p| p.male.is_some()) && b.nesting.patch.is_some_and(|p| p.male.is_some()), "fixture: two seated patches at the save");
    assert!(a.nesting.nest.is_some() || b.nesting.nest.is_some(), "fixture: a brood under way at the save");
    let until = s.f.tick + 150;
    s.f.body_mut(s.ff).nesting.shun = Some((s.fa, until));
    let fledged0 = s.f.view().ledger.nesting.fledged;
    let bytes = (s.w.save(), cubarium_voxel_flora::snapshot::encode(&s.flora), s.f.save());

    let older = cubarium_voxel::statecodec::retag(&bytes.2, 102).expect("a named envelope");
    assert!(Fauna::load(&older).is_err(), "a 102-schema save is refused, not converted");

    let w = World::load(&bytes.0).expect("the world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes.1, &w).expect("the plants load");
    let mut f = Fauna::load_in_world(&bytes.2, &w).expect("the animals load");
    f.prepare_routes(&w.view(), 1);
    drive(&mut f);
    for x in s.f.animals() {
        same_nesting(&x.nesting, &body(&f, x.id).nesting, &format!("body {} right after the load", x.id));
    }
    let mut l = Scene { w, flora, f, fa: s.fa, fb: s.fb, ff: s.ff };
    for _ in 0..200 {
        tick(&mut s);
        tick(&mut l);
    }
    assert!(s.f.tick > until, "fixture: past the shun's end");
    assert!(s.f.view().ledger.nesting.fledged > fledged0, "fixture: young fledged after the save");
    assert_eq!(bellwings(&s.f), bellwings(&l.f), "the same bodies");
    for x in s.f.animals() {
        same_nesting(&x.nesting, &body(&l.f, x.id).nesting, &format!("body {} 200 ticks after the save", x.id));
    }
    let (p, q) = (s.f.view().ledger.nesting, l.f.view().ledger.nesting);
    assert_eq!((p.claims, p.seats_taken, p.broods, p.eggs, p.hatched, p.fledged, p.chases, p.sips_broken, p.sips_shunned), (q.claims, q.seats_taken, q.broods, q.eggs, q.hatched, q.fledged, q.chases, q.sips_broken, q.sips_shunned), "the nesting books");
}

// ------------------------------------------------------------------ 10. pollination

/// A wet soil plain 16 × 18 × 8 at 0.25 m, the day held at noon.
fn noon_plain() -> World {
    let (w, d) = (16u32, 8u32);
    let mut world = World::empty(VoxelConfig { width: w, height: 18, depth: d, voxel_m: V, seed: 5, day: DayClock { start_hour: 12.0, ..DayClock::default() }, ..VoxelConfig::default() });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..d {
        for x in 0..i64::from(w) {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Two lanternberries flowering together; bush A visited `va` times and bush B `vb` times while
/// in flower; their crops once made, as shares of a full crop. `edit` sets the visit rule.
fn crops(va: u32, vb: u32, edit: impl FnOnce(&mut FloraConfig)) -> (f64, f64) {
    let mut world = noon_plain();
    let mut c = FloraConfig::default();
    c.step_every = 1;
    let l = &mut c.lanternberry;
    l.flower_s = 30.0;
    l.fruit_per_s = 1e-3;
    l.fruit_cap = 2e-3;
    l.fruit_drop_s = 1e9;
    l.fruit_rest_s = 0.0;
    l.propagule_rate = 0.0;
    l.transpiration_m_per_s = 0.0;
    edit(&mut c);
    let mut flora = Flora::new(c);
    let wood = flora.config().lanternberry.wood_max;
    let (a, b) = (Site { x: 3, y: 2, z: 4 }, Site { x: 11, y: 2, z: 4 });
    for s in [a, b] {
        assert!(flora.apply(&world, FloraCommand::Seed { x: i64::from(s.x), z: s.z, species: Species::Lanternberry, wood }), "fixture: a bush");
    }
    let stand = |f: &Flora, s: Site| *f.view().stand_at(s).expect("the bush lives");
    let mut n = 0;
    while ![a, b].iter().all(|&s| stand(&flora, s).crop.phase == CropPhase::Flower && stand(&flora, s).nectar > 0.0) {
        assert!(n < 400, "fixture: both bushes flower");
        flora.step(&mut world);
        n += 1;
    }
    for (s, k) in [(a, va), (b, vb)] {
        for i in 0..k {
            assert!(flora.visit_stand(s), "fixture: visit {i} booked");
        }
    }
    let made = |f: &Flora, s: Site| {
        let st = stand(f, s);
        st.crop.phase == CropPhase::Fruit && st.crop.to_make == 0.0 && st.fruit > 0.0
    };
    let mut n = 0;
    while ![a, b].iter().all(|&s| made(&flora, s)) {
        assert!(n < 1600, "fixture: both crops are made");
        flora.step(&mut world);
        n += 1;
    }
    let cap = flora.config().lanternberry.fruit_cap;
    (stand(&flora, a).fruit / cap, stand(&flora, b).fruit / cap)
}

/// **Requirement 10.** The set law (`floor + (1 − floor) · min(1, visits / pollination_visits)`
/// of a full crop): with the shipped rule one visit sets a full crop (the owner's call, 1);
/// raised to 4 visits with a floor of 0.2, one visit sets 0.2 + 0.8 / 4 = 0.4 of a crop and
/// four set a full one.
#[test]
fn indep_one_visit_sets_a_full_lanternberry_crop_and_a_raised_count_is_honoured() {
    let (one, none) = crops(1, 0, |_| {});
    close(one, 1.0, "one visit with the shipped rule");
    assert!(none < 1.0, "fixture: an unvisited bush sets less than a full crop ({none})");
    let (one, four) = crops(1, 4, |c| {
        c.lanternberry.pollination_visits = 4.0;
        c.lanternberry.pollination_floor = 0.2;
    });
    close(one, 0.4, "one visit of four needed");
    close(four, 1.0, "four visits of four");
}
