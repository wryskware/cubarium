//! BELLWING-LIFE: the nesting life's mechanisms, with explicit knobs (a handful of flowers, a
//! claim of a few units, the clock every tick): none reads a shipped default. Expectations come
//! from the brief's rules, worked by hand.

use super::*;
use crate::{Actions, Command, Fauna, FaunaConfig, Founder, Pose, Scripted, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};

const BW: Founder = Founder::Bellwing;
/// Where bodies of the wrong sex for a case are put: far from every flower.
const PARK_X: f64 = 13.0;

/// A plain 64 × 8 at 0.25 m (16 m round the ring), soil rows 1..=3, the day clock off.
fn plain() -> World {
    let (width, depth) = (64u32, 8u32);
    let mut world = World::empty(VoxelConfig {
        width,
        height: 14,
        depth,
        voxel_m: 0.25,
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

/// `n` bloomcrowns in a row from column 8 (x 2.1 m) on row 4, grown until they hold nectar.
fn flowers(world: &mut World, n: u32) -> Flora {
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    let wood = 0.23 * flora.config().species(Species::Bloomcrown).wood_max;
    for k in 0..n {
        assert!(flora.apply(world, FloraCommand::Seed { x: 8 + 2 * i64::from(k), z: 4, species: Species::Bloomcrown, wood }), "fixture: crown {k}");
    }
    for _ in 0..60 {
        flora.step(world);
    }
    let fv = flora.view();
    assert_eq!(fv.stands.iter().filter(|s| s.species == Species::Bloomcrown && s.nectar > 0.0).count(), n as usize, "fixture: every crown holds nectar");
    flora
}

/// The units' centre x: the middle of the row of `n` crowns.
fn middle(n: u32) -> f64 {
    (8.0 + f64::from(n.saturating_sub(1))) * 0.25 + 0.125
}

/// The config: bellwings awake always, the nesting clock every tick, a claim of `units` units
/// within 2 m, kept at any count, and `edit` on top.
fn config(units: f64, edit: impl FnOnce(&mut Nesting)) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[BW.index()];
    p.active = crate::Activity::Always;
    let mut t = p.nest.expect("the bellwing nests");
    t.step_s = DT;
    t.patch_units = units;
    t.patch_radius_m = 2.0;
    t.keep_units = 0.0;
    edit(&mut t);
    p.nest = Some(t);
    c
}

/// A bellwing of the asked sex aloft at `(x, 1.0)`: bodies of the other sex made on the way are
/// parked far from the flowers. Its id.
fn bellwing(fauna: &mut Fauna, world: &World, x: f64, female: bool, stores: StartingStores) -> u64 {
    loop {
        let id = fauna.view().ledger.births;
        let ok = is_female(id) == female;
        let pose = Pose { x: if ok { x } else { PARK_X }, z: 1.0, heading_rad: 0.0, y_m: 2.0 };
        assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: BW, stores }), "fixture: a bellwing aloft");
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
        step(cx, &view, flora, &mut born);
        born
    })
}

fn body(fauna: &Fauna, id: u64) -> Animal {
    *fauna.animals().iter().find(|a| a.id == id).expect("the body lives")
}

/// With fewer flowering units in reach than the claim needs, a female claims nothing and lays
/// nothing; with exactly enough she claims (the threshold, by hand: 3 crowns, a claim of 4 or 3).
#[test]
fn a_female_short_of_the_claims_units_claims_and_lays_nothing() {
    for (units, claims) in [(4.0, false), (3.0, true)] {
        let mut world = plain();
        let mut flora = flowers(&mut world, 3);
        let mut fauna = Fauna::new(config(units, |t| t.brood_needs_male = false));
        let her = bellwing(&mut fauna, &world, middle(3), true, StartingStores::FULL);
        for _ in 0..5 {
            nest_step(&mut fauna, &world, &mut flora);
        }
        let a = body(&fauna, her);
        assert_eq!(a.nesting.patch.is_some(), claims, "claim of {units} units at 3 crowns");
        if !claims {
            assert!(a.nesting.nest.is_none(), "no patch, no nest");
            assert_eq!(fauna.view().ledger.nesting.eggs, 0);
        }
    }
}

/// Two females at the same flowers: one claim, and no two claims ever overlap.
#[test]
fn two_females_cannot_hold_the_same_flowers() {
    let mut world = plain();
    let mut flora = flowers(&mut world, 4);
    let mut fauna = Fauna::new(config(4.0, |_| {}));
    let a = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
    let b = bellwing(&mut fauna, &world, middle(4) + 0.1, true, StartingStores::FULL);
    for _ in 0..5 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    let held: Vec<Patch> = [a, b].iter().filter_map(|&id| body(&fauna, id).nesting.patch).collect();
    assert_eq!(held.len(), 1, "one claim on four crowns that make one patch: {held:?}");
    assert_eq!(fauna.view().ledger.nesting.claims, 1);
}

/// A male alone at plenty of flowers claims nothing.
#[test]
fn males_never_claim() {
    let mut world = plain();
    let mut flora = flowers(&mut world, 4);
    let mut fauna = Fauna::new(config(2.0, |_| {}));
    let him = bellwing(&mut fauna, &world, middle(4), false, StartingStores::FULL);
    for _ in 0..5 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    assert!(body(&fauna, him).nesting.patch.is_none());
    assert_eq!(fauna.view().ledger.nesting.claims, 0);
}

/// Two males in one held patch: exactly one takes the seat, and her patch names him.
#[test]
fn a_patch_never_has_two_males() {
    let mut world = plain();
    let mut flora = flowers(&mut world, 4);
    let mut fauna = Fauna::new(config(4.0, |_| {}));
    let her = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
    let m1 = bellwing(&mut fauna, &world, middle(4) - 0.1, false, StartingStores::FULL);
    let m2 = bellwing(&mut fauna, &world, middle(4) + 0.1, false, StartingStores::FULL);
    for _ in 0..5 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    let seated: Vec<u64> = [m1, m2].into_iter().filter(|&m| body(&fauna, m).nesting.seat == Some(her)).collect();
    assert_eq!(seated.len(), 1, "one male a patch");
    assert_eq!(body(&fauna, her).nesting.patch.and_then(|p| p.male), Some(seated[0]));
}

/// With `brood_needs_male` on a lone holder starts no brood; once a male takes the seat she lays,
/// paying the eggs out of her own reserve (her stored matter is unchanged by the laying: it moved
/// into her nest); and while that brood runs no second one starts, even past the interval.
#[test]
fn a_brood_needs_the_male_is_paid_by_the_mother_and_is_never_doubled() {
    let mut world = plain();
    let mut flora = flowers(&mut world, 4);
    let mut fauna = Fauna::new(config(4.0, |t| {
        t.brood_needs_male = true;
        t.egg_fraction = 0.05;
        t.brood_well_fed = 1;
        t.brood_interval_s = 0.0;
        t.incubation_s = 1.0e9;
    }));
    let her = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
    for _ in 0..5 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    let lone = body(&fauna, her);
    assert!(lone.nesting.patch.is_some(), "fixture: she holds the patch");
    assert!(lone.nesting.nest.is_none(), "no brood without the patch's male");
    let him = bellwing(&mut fauna, &world, middle(4), false, StartingStores::FULL);
    let before = body(&fauna, her);
    nest_step(&mut fauna, &world, &mut flora);
    let after = body(&fauna, her);
    assert_eq!(body(&fauna, him).nesting.seat, Some(her), "fixture: he took the seat");
    let nest = after.nesting.nest.expect("she lays once the male is seated");
    assert!(nest.count >= 1);
    let paid = before.reserve - after.reserve;
    assert!((paid - nest.organic).abs() <= 1e-12 * paid.max(1e-12), "the eggs are her reserve: paid {paid}, nest {}", nest.organic);
    assert!((before.stored_organic() - after.stored_organic()).abs() <= 1e-12, "the laying moves her matter, it makes none");
    for _ in 0..10 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    assert_eq!(fauna.view().ledger.nesting.broods, 1, "one brood at a time");
    assert_eq!(body(&fauna, her).nesting.nest.map(|n| n.organic), Some(nest.organic), "the eggs stay as laid");
}

/// A template bellwing and a world view for the pure territory checks.
fn template() -> (World, Animal) {
    let world = plain();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let id = bellwing(&mut fauna, &world, 2.0, true, StartingStores::FULL);
    (world, body(&fauna, id))
}

fn with(t: &Animal, id: u64, x: f64) -> Animal {
    let mut a = *t;
    a.id = id;
    a.pose.x = x;
    a.state = crate::State::Resting;
    a.nesting = NestState::default();
    a
}

fn ids(female: bool) -> impl Iterator<Item = u64> {
    (0u64..).filter(move |&i| is_female(i) == female)
}

/// The territory at a sip, by hand: the patch's female and male never chase each other; either
/// chases an intruder of either sex, the nearer that senses it; their own fledgling inside the
/// grace time is let be and after it chased; a body shunning the patch passes it up; a seatless
/// male at a patch whose seat is taken is chased, at one whose seat is free he is let be.
#[test]
fn the_residents_chase_intruders_and_never_each_other_or_their_young_in_grace() {
    let (world, t) = template();
    let view = world.view();
    let table = Nesting::default();
    let ring = view.config.wrap_m();
    let mut fs = ids(true);
    let mut ms = ids(false);
    let (f_id, intruder_f) = (fs.next().unwrap(), fs.next().unwrap());
    let (m_id, intruder_m) = (ms.next().unwrap(), ms.next().unwrap());
    let mut female = with(&t, f_id, 3.0);
    let mut male = with(&t, m_id, 2.5);
    female.nesting.patch = Some(Patch { x_m: 2.5, z_m: 1.0, r_m: 1.0, low_s: 0.0, male: Some(m_id), nest_at: None });
    male.nesting.seat = Some(f_id);
    let claims = ClaimMap::of(&view, vec![Disc { owner: f_id, male: Some(m_id), x_m: 2.5, z_m: 1.0, r_m: 1.0 }], 0);
    let bodies = [female, male];
    let of = |id: u64| bodies.iter().find(|a| a.id == id);
    let at = |me: &Animal, tick: u64| intrusion(&table, &claims, me, 2.4, 1.0, tick, ring, &of);
    assert_eq!(at(&female, 0), Intrusion::Free, "she sips at her own patch");
    assert_eq!(at(&male, 0), Intrusion::Free, "he is not chased by his female");
    let stranger = with(&t, intruder_f, 2.4);
    assert_eq!(at(&stranger, 0), Intrusion::Chased(m_id), "the male, nearer, chases a female intruder");
    let lone_male = with(&t, intruder_m, 2.4);
    assert_eq!(at(&lone_male, 0), Intrusion::Chased(m_id), "a second male at a seated patch is chased");
    // Her young: let be inside the grace time, chased after it.
    let mut young = with(&t, intruder_f, 2.4);
    young.nesting.fledged = Some((f_id, 100));
    let grace = (table.young_grace_s / DT) as u64;
    assert_eq!(at(&young, 100 + grace / 2), Intrusion::Free);
    assert!(matches!(at(&young, 100 + grace + 1), Intrusion::Chased(_)));
    // A shunning body passes the patch up.
    let mut shy = with(&t, intruder_f, 2.4);
    shy.nesting.shun = Some((f_id, 50));
    assert_eq!(at(&shy, 10), Intrusion::Shunned);
    // At a patch whose male seat is free a seatless male is let be (he takes the seat).
    let open = ClaimMap::of(&view, vec![Disc { owner: f_id, male: None, x_m: 2.5, z_m: 1.0, r_m: 1.0 }], 0);
    let mut alone = female;
    alone.nesting.patch = Some(Patch { male: None, ..female.nesting.patch.unwrap() });
    let only = [alone];
    let of2 = |id: u64| only.iter().find(|a| a.id == id);
    assert_eq!(intrusion(&table, &open, &lone_male, 2.4, 1.0, 0, ring, of2), Intrusion::Free);
    // Asleep and out of sense residents chase nobody.
    let mut sleepy = bodies;
    for b in &mut sleepy {
        b.state = crate::State::Asleep;
    }
    let of3 = |id: u64| sleepy.iter().find(|a| a.id == id);
    assert_eq!(intrusion(&table, &claims, &stranger, 2.4, 1.0, 0, ring, of3), Intrusion::Free);
}

/// **At the flowers**: a hungry female floater held feeding over a crown gets nectar there when
/// no claim covers it; with a holder awake beside it whose patch covers the crown, its sip is
/// broken, it is chased (the books say so) and it takes no nectar after, ending with less
/// matter than the free floater, while the holder herself sips at a crown of her own patch. Both
/// sides are the same scene but for the holder's claim.
#[test]
fn an_intruder_at_a_held_patch_is_chased_and_gets_less_than_at_a_free_flower() {
    const TICKS: usize = 200;
    let run = |claimed: bool| {
        let mut world = plain();
        let mut flora = flowers(&mut world, 2);
        // No new claims in this scene (a claim needs far more units than there are).
        let mut fauna = Fauna::new(config(1000.0, |_| {}));
        let fv = flora.view();
        let crowns: Vec<(f64, f64, f64)> = fv
            .stands
            .iter()
            .filter(|s| s.species == Species::Bloomcrown)
            .map(|s| {
                let head = fv.profile_layers(s).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("a head");
                ((f64::from(s.site.x) + 0.5) * 0.25, (f64::from(s.site.z) + 0.5) * 0.25, (head + 1) as f64 * 0.25)
            })
            .collect();
        let place = |fauna: &mut Fauna, female: bool, (x, z, top): (f64, f64, f64)| -> u64 {
            loop {
                let id = fauna.view().ledger.births;
                let ok = is_female(id) == female;
                let placed = (0..40).any(|k| {
                    let pose = if ok { Pose { x, z, heading_rad: 0.0, y_m: top + 0.02 + 0.01 * f64::from(k) } } else { Pose { x: PARK_X, z: 1.0, heading_rad: 0.0, y_m: 2.0 } };
                    fauna.apply(&world, Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::HUNGRY })
                });
                assert!(placed, "fixture: a bellwing over its crown");
                if ok {
                    return id;
                }
            }
        };
        let floater = place(&mut fauna, true, crowns[0]);
        let holder = place(&mut fauna, true, crowns[1]);
        for id in [floater, holder] {
            assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]).lifting(0.0))));
            fauna.body_mut(id).eating = true;
        }
        if claimed {
            let (x0, z0, _) = crowns[0];
            let (x1, _, _) = crowns[1];
            fauna.body_mut(holder).nesting.patch = Some(Patch { x_m: 0.5 * (x0 + x1), z_m: z0, r_m: 1.5, low_s: 0.0, male: None, nest_at: None });
        }
        nest_step(&mut fauna, &world, &mut flora);
        for _ in 0..TICKS {
            fauna.step_with(&world, &mut flora, 1);
        }
        let f = body(&fauna, floater);
        let h = body(&fauna, holder);
        (f.stored_organic(), f.last_bloom.is_some(), h.last_bloom.is_some(), fauna.view().ledger.nesting)
    };
    let (free_matter, free_sipped, _, free_books) = run(false);
    assert!(free_sipped, "fixture: the floater sips at a free flower");
    assert_eq!(free_books.chases, 0);
    let (held_matter, held_sipped, holder_sipped, books) = run(true);
    assert!(books.chases >= 1 && books.sips_broken >= 1, "the holder chased the intruder: {books:?}");
    assert!(!held_sipped, "the intruder took no nectar in the held patch");
    assert!(holder_sipped, "the holder feeds in her own patch");
    assert!(held_matter < free_matter, "less matter at the held patch: {held_matter} against {free_matter}");
}

/// The bellwing's life has no insect stage: its default table carries no larvae, its animal
/// rule does not breed, and a bellwing feeding at crowns for a while puts no egg on a host and no
/// larva in the field.
#[test]
fn no_bellwing_egg_or_larva_is_ever_placed_on_a_host() {
    let c = FaunaConfig::default();
    let p = c.founder(BW);
    assert!(p.larva.is_none(), "no larva table");
    assert!(!p.core.reproduction.breeds, "the animal rule does not breed");
    assert!(p.nest.is_some(), "it nests");
    let mut world = plain();
    let mut flora = flowers(&mut world, 4);
    let mut fauna = Fauna::new(config(4.0, |t| t.brood_needs_male = false));
    let _her = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
    for _ in 0..300 {
        fauna.step_with(&world, &mut flora, 1);
    }
    let v = fauna.view();
    assert!(v.larvae.is_empty(), "no larvae in the field");
    assert!(v.clutches.iter().all(|c| c.lineage != BW), "no bellwing clutch");
    assert_eq!(v.ledger.larva.eggs_laid, 0);
}

/// **BELLWING-LIFE-FIX: the mother feeds the nest by being there.** Four crowns, a lone holder
/// (the male rule off), eggs of 0.05 that hatch at once and nestlings owed their growth to 0.1
/// over 40 ticks (a twelve-step test never fledges them; what she owes after ten steps away,
/// 0.025 `body_max`, is well inside her reserve above the floor).
/// At the nest (her claim's centre, 0.25 m from the nest's crown, `feed_m` 1 m) the first
/// hatched step is a visit and feeds them. Moved 8 m away, ten steps feed nothing: the nest's
/// matter stays, its owed growth and unfed clock rise, and her reserve is not touched. Back at
/// the nest's plant, one step is one more visit, pays what is owed from her reserve (the matter
/// moves from her to the nest) and stops the unfed clock.
#[test]
fn the_nestlings_are_fed_only_while_she_is_at_the_nest() {
    let mut world = plain();
    let mut flora = flowers(&mut world, 4);
    let mut fauna = Fauna::new(config(4.0, |t| {
        t.brood_needs_male = false;
        t.egg_fraction = 0.05;
        t.fledge_fraction = 0.1;
        t.lay_wait_s = 1e9;
        t.brood_interval_s = 1e9;
        t.brood_starve_s = 1e9;
        t.incubation_s = DT;
        t.nestling_s = 40.0 * DT;
        t.feed_m = 1.0;
    }));
    let her = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
    let mut steps = 0;
    while !body(&fauna, her).nesting.nest.is_some_and(|n| n.hatched) {
        assert!(steps < 10, "fixture: she lays and the eggs hatch");
        nest_step(&mut fauna, &world, &mut flora);
        steps += 1;
    }
    nest_step(&mut fauna, &world, &mut flora);
    let fed = body(&fauna, her).nesting.nest.expect("the brood");
    assert!(fed.present && fauna.view().ledger.nesting.visits == 1, "at the nest: a visit {fed:?}");
    assert!(fed.unfed_s == 0.0 && fed.owed <= 1e-12, "fed in full at the nest: {fed:?}");

    fauna.body_mut(her).pose.x = middle(4) + 8.0;
    let away = body(&fauna, her);
    for _ in 0..10 {
        nest_step(&mut fauna, &world, &mut flora);
    }
    let left = body(&fauna, her);
    let n = left.nesting.nest.expect("the brood still there");
    assert_eq!(n.organic, fed.organic, "nothing fed while she is away");
    assert!(n.owed > 0.0 && n.unfed_s > 0.0 && !n.present, "owed and going hungry: {n:?}");
    assert_eq!(left.reserve, away.reserve, "her reserve untouched while away");

    let site = crate::Pose::at_site(n.site, 0.25);
    fauna.body_mut(her).pose.x = site.x;
    fauna.body_mut(her).pose.z = site.z;
    nest_step(&mut fauna, &world, &mut flora);
    let back = body(&fauna, her);
    let m = back.nesting.nest.expect("the brood");
    assert_eq!(fauna.view().ledger.nesting.visits, 2, "back at the nest: one more visit");
    assert!(m.organic > n.organic && m.unfed_s == 0.0 && m.owed <= 1e-12, "she pays what was owed: {m:?}");
    assert!((back.reserve - (left.reserve - (m.organic - n.organic))).abs() <= 1e-9 * left.reserve, "paid from her reserve");
}

/// **BELLWING-LIFE-FIX: a chase has a chaser.** The held-patch scene of the test above (a hungry
/// intruder held feeding over a crown of a holder's patch, both scripted to hover): when the
/// sip is broken the holder takes the intruder as her chase target, ending `chase_s` (1 s) on,
/// and the intruder shuns her patch.
#[test]
fn a_broken_sip_gives_the_resident_its_intruder_to_chase() {
    let mut world = plain();
    let mut flora = flowers(&mut world, 2);
    let mut fauna = Fauna::new(config(1000.0, |t| t.chase_s = 1.0));
    let fv = flora.view();
    let crowns: Vec<(f64, f64, f64)> = fv
        .stands
        .iter()
        .filter(|s| s.species == Species::Bloomcrown)
        .map(|s| {
            let head = fv.profile_layers(s).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("a head");
            ((f64::from(s.site.x) + 0.5) * 0.25, (f64::from(s.site.z) + 0.5) * 0.25, (head + 1) as f64 * 0.25)
        })
        .collect();
    let place = |fauna: &mut Fauna, female: bool, (x, z, top): (f64, f64, f64)| -> u64 {
        loop {
            let id = fauna.view().ledger.births;
            let ok = is_female(id) == female;
            let placed = (0..40).any(|k| {
                let pose = if ok { Pose { x, z, heading_rad: 0.0, y_m: top + 0.02 + 0.01 * f64::from(k) } } else { Pose { x: PARK_X, z: 1.0, heading_rad: 0.0, y_m: 2.0 } };
                fauna.apply(&world, Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::HUNGRY })
            });
            assert!(placed, "fixture: a bellwing over its crown");
            if ok {
                return id;
            }
        }
    };
    let intruder = place(&mut fauna, true, crowns[0]);
    let holder = place(&mut fauna, true, crowns[1]);
    for id in [intruder, holder] {
        assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]).lifting(0.0))));
        fauna.body_mut(id).eating = true;
    }
    let (x0, z0, _) = crowns[0];
    let (x1, _, _) = crowns[1];
    fauna.body_mut(holder).nesting.patch = Some(Patch { x_m: 0.5 * (x0 + x1), z_m: z0, r_m: 1.5, low_s: 0.0, male: None, nest_at: None });
    nest_step(&mut fauna, &world, &mut flora);
    let mut chased_at = None;
    for _ in 0..200 {
        fauna.step_with(&world, &mut flora, 1);
        if fauna.view().ledger.nesting.chases >= 1 {
            chased_at = Some(fauna.tick);
            break;
        }
    }
    let now = chased_at.expect("the holder breaks the intruder's sip");
    let (target, until) = body(&fauna, holder).nesting.chase.expect("the holder has a chase");
    assert_eq!(target, intruder, "she chases the intruder");
    let ticks = cubarium_voxel::ticks_at_least_one(1.0);
    assert!(until > now && until <= now + ticks, "the chase ends chase_s on: at {now}, until {until}, {ticks} ticks");
    assert!(body(&fauna, intruder).nesting.shun.is_some_and(|(h, _)| h == holder), "the intruder shuns her patch");
}

/// Every bellwing in `fauna` but `ids` hovers in place on a script (the bodies of the other sex
/// [`bellwing`] parked); the bodies in `ids` get their lineage's heuristic, so the nesting
/// steering flies them.
fn drive_only(fauna: &mut Fauna, world: &World, ids: &[u64]) {
    fauna.prepare_routes(&world.view(), 1);
    let teachers = fauna.config().teachers;
    let all: Vec<u64> = fauna.animals().iter().map(|a| a.id).collect();
    for id in all {
        let c: Box<dyn crate::Controller> = if ids.contains(&id) {
            crate::heuristic(BW, teachers)
        } else {
            Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]).lifting(0.0))
        };
        assert!(fauna.set_controller(id, c));
    }
}

/// **BELLWING-LIFE-FIX2: a female with no patch goes looking for one.** Four crowns (a claim of
/// 4 units within 2 m) and a fed female 7 m off, round the 16 m ring, every other body still.
/// By hand, the free patch is the disc on the first crown (x 2.125 m) out to its 4th unit,
/// 1.5 m. One nesting step gives her that patch as her goal with `seek_m` 10, and none with
/// `seek_m` 5 (it lies 7.75 m off). Stepped on her heuristic with `seek_m` 10 she flies there
/// and claims it, on the crowns, within 30 s (7 m at the bellwing's 1 m/s cruise is about 7 s).
#[test]
fn a_patchless_female_flies_to_a_free_patch_in_reach_and_claims_it() {
    let scene = |seek_m: f64| {
        let mut world = plain();
        let flora = flowers(&mut world, 4);
        let mut fauna = Fauna::new(config(4.0, |t| t.seek_m = seek_m));
        let her = bellwing(&mut fauna, &world, middle(4) + 7.0, true, StartingStores::FULL);
        (world, flora, fauna, her)
    };
    let (world, mut flora, mut fauna, her) = scene(5.0);
    nest_step(&mut fauna, &world, &mut flora);
    assert_eq!(body(&fauna, her).nesting.seek, None, "a free patch beyond seek_m is not known");

    let (world, mut flora, mut fauna, her) = scene(10.0);
    nest_step(&mut fauna, &world, &mut flora);
    let goal = body(&fauna, her).nesting.seek.expect("the free patch within seek_m is her goal");
    assert!((goal.x_m - 2.125).abs() <= 1e-9 && (goal.r_m - 1.5).abs() <= 1e-9, "the free patch on the first crown: {goal:?}");
    drive_only(&mut fauna, &world, &[her]);
    for _ in 0..600 {
        fauna.step_with(&world, &mut flora, 1);
        if body(&fauna, her).nesting.patch.is_some() {
            break;
        }
    }
    let got = body(&fauna, her).nesting.patch.expect("in reach of a free patch she reaches it and claims it");
    assert!((got.x_m - middle(4)).abs() <= 1.5, "her claim is on the crowns: {got:?}");
    assert_eq!(body(&fauna, her).nesting.seek, None, "a holder seeks nothing");
}

/// **BELLWING-LIFE-FIX2: a male with no seat goes looking for a female with a patch.** A female
/// holds the four crowns alone (by hand her disc is centred where she is, out to the 4th unit
/// at about 0.76 m); a fed male 7 m off. One nesting step gives him her patch as his goal with
/// `seek_m` 10, none with `seek_m` 5, and none while he shuns her patch. Stepped on their
/// heuristics with `seek_m` 10 he flies to her patch and takes its male seat within 30 s (her
/// patch names him), and she is never driven off her patch to look: she holds it throughout.
#[test]
fn a_seatless_male_flies_to_a_lone_females_patch_and_takes_the_seat() {
    let scene = |seek_m: f64| {
        let mut world = plain();
        let mut flora = flowers(&mut world, 4);
        let mut fauna = Fauna::new(config(4.0, |t| {
            t.seek_m = seek_m;
            t.lay_wait_s = 1e9;
            t.brood_well_fed = 1000;
        }));
        let her = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
        nest_step(&mut fauna, &world, &mut flora);
        let p = body(&fauna, her).nesting.patch.expect("fixture: she holds the crowns");
        let him = bellwing(&mut fauna, &world, middle(4) + 7.0, false, StartingStores::FULL);
        assert!(ring_dist(&world, (body(&fauna, him).pose.x, 1.0), (p.x_m, p.z_m)) > p.r_m + 5.0, "fixture: he starts outside her patch");
        (world, flora, fauna, her, him, p)
    };
    let (world, mut flora, mut fauna, _, him, _) = scene(5.0);
    nest_step(&mut fauna, &world, &mut flora);
    assert_eq!(body(&fauna, him).nesting.seek, None, "a patch beyond seek_m is not known");

    let (world, mut flora, mut fauna, her, him, p) = scene(10.0);
    let tick = fauna.tick;
    fauna.body_mut(him).nesting.shun = Some((her, tick + 1_000_000));
    nest_step(&mut fauna, &world, &mut flora);
    assert_eq!(body(&fauna, him).nesting.seek, None, "a patch he shuns is not sought");
    fauna.body_mut(him).nesting.shun = None;
    nest_step(&mut fauna, &world, &mut flora);
    let goal = body(&fauna, him).nesting.seek.expect("her patch with its free seat is his goal");
    assert!((goal.x_m - p.x_m).abs() <= 1e-9 && (goal.r_m - p.r_m).abs() <= 1e-9, "his goal is her disc: {goal:?} {p:?}");
    drive_only(&mut fauna, &world, &[her, him]);
    for _ in 0..600 {
        fauna.step_with(&world, &mut flora, 1);
        assert!(body(&fauna, her).nesting.patch.is_some(), "she keeps her patch");
        if body(&fauna, him).nesting.seat.is_some() {
            break;
        }
    }
    assert_eq!(body(&fauna, him).nesting.seat, Some(her), "he took her patch's seat");
    assert_eq!(body(&fauna, her).nesting.patch.and_then(|p| p.male), Some(him), "her patch names him");
}

fn ring_dist(world: &World, a: (f64, f64), b: (f64, f64)) -> f64 {
    world.config().wrap_m().dist2(a, b).sqrt()
}

/// **BELLWING-LIFE-FIX2: the young grow as fast as she feeds them.** A lone holder at her nest
/// (the male rule off), eggs of 0.05 and young of 0.1 `body_max`, hatching at once, nestlings
/// owed their growth over 40 steps, a starve time of 10 steps. Each step her reserve is set to
/// her floor plus `share` of the growth that falls due in a step, so that is all she can pay.
/// By hand: at 0.4 of the schedule she never goes short (0.4 ≥ `feed_short_share` 0.25) and
/// the brood fledges after 40 / 0.4 = 100 fed steps, two young; at 0.2 every step is short and
/// the brood fails after its 10 steps, fledging nobody.
#[test]
fn a_mother_feeding_under_the_schedule_raises_her_brood_more_slowly() {
    let run = |share: f64| -> (Option<usize>, NestBooks) {
        let mut world = plain();
        let mut flora = flowers(&mut world, 4);
        let mut fauna = Fauna::new(config(4.0, |t| {
            t.brood_needs_male = false;
            t.egg_fraction = 0.05;
            t.fledge_fraction = 0.1;
            t.lay_wait_s = 1e9;
            t.brood_interval_s = 1e9;
            t.incubation_s = DT;
            t.nestling_s = 40.0 * DT;
            t.brood_starve_s = 10.0 * DT;
            t.feed_short_share = 0.25;
            t.feed_m = 1.0;
        }));
        let her = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
        let mut steps = 0;
        while !body(&fauna, her).nesting.nest.is_some_and(|n| n.hatched) {
            assert!(steps < 10, "fixture: she lays and the eggs hatch");
            nest_step(&mut fauna, &world, &mut flora);
            steps += 1;
        }
        let a = body(&fauna, her);
        let nest = a.nesting.nest.unwrap();
        assert_eq!(nest.count, 2, "fixture: a brood of two");
        let site = crate::Pose::at_site(nest.site, 0.25);
        fauna.body_mut(her).pose.x = site.x;
        fauna.body_mut(her).pose.z = site.z;
        let bm = fauna.config().founder(BW).core.body_max;
        let floor = 0.25 * fauna.config().founder(BW).core.reserve_cap * a.body;
        // Two young, 0.05 -> 0.1 body_max each over 40 steps.
        let due = 2.0 * 0.05 * bm / 40.0;
        for k in 1..=200 {
            fauna.body_mut(her).reserve = floor + share * due;
            let young = nest_step(&mut fauna, &world, &mut flora);
            if !young.is_empty() {
                assert_eq!(young.len(), 2);
                return (Some(k), fauna.view().ledger.nesting);
            }
            if body(&fauna, her).nesting.nest.is_none() {
                return (None, fauna.view().ledger.nesting);
            }
        }
        panic!("the brood neither fledged nor failed in 200 steps");
    };
    let (fledged_at, books) = run(0.4);
    let k = fledged_at.expect("fed at 0.4 of the schedule the brood fledges");
    assert!((99..=101).contains(&k), "it fledges after about 100 fed steps, not {k}");
    assert_eq!((books.fledged, books.failed_unfed), (2, 0), "{books:?}");
    let (fledged_at, books) = run(0.2);
    assert!(fledged_at.is_none(), "fed under the short share the brood fails");
    assert_eq!((books.fledged, books.failed_unfed), (0, 1), "{books:?}");
}

/// **BELLWING-LIFE-FIX2: a failed brood is followed by a new one after the short wait.** A lone
/// holder (the male rule off) lays, the eggs hatch at once, and she is moved 8 m off so the
/// brood fails unfed after 5 steps. The ticks advance one a step. With `retry_s` 20 ticks and
/// `brood_interval_s` far longer, her next brood begins exactly 20 ticks after the failure;
/// before that she lays nothing.
#[test]
fn a_failed_brood_is_followed_by_a_new_one_after_the_short_wait() {
    let mut world = plain();
    let mut flora = flowers(&mut world, 4);
    let mut fauna = Fauna::new(config(4.0, |t| {
        t.brood_needs_male = false;
        t.egg_fraction = 0.05;
        t.fledge_fraction = 0.1;
        t.lay_wait_s = 1e9;
        t.brood_interval_s = 1e9;
        t.incubation_s = DT;
        t.nestling_s = 1e9;
        t.brood_starve_s = 5.0 * DT;
        t.retry_s = 20.0 * DT;
    }));
    let her = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
    let step = |fauna: &mut Fauna, flora: &mut Flora| {
        nest_step(fauna, &world, flora);
        fauna.tick += 1;
    };
    let mut k = 0;
    while !body(&fauna, her).nesting.nest.is_some_and(|n| n.hatched) {
        assert!(k < 10, "fixture: she lays and the eggs hatch");
        step(&mut fauna, &mut flora);
        k += 1;
    }
    fauna.body_mut(her).pose.x = middle(4) + 8.0;
    let mut k = 0;
    while body(&fauna, her).nesting.nest.is_some() {
        assert!(k < 20, "fixture: the brood fails unfed");
        step(&mut fauna, &mut flora);
        k += 1;
    }
    let failed_at = fauna.tick - 1;
    assert_eq!(fauna.view().ledger.nesting.failed_unfed, 1, "fixture: it failed unfed");
    fauna.body_mut(her).pose.x = middle(4);
    fauna.body_mut(her).reserve = fauna.config().founder(BW).core.reserve_cap * body(&fauna, her).body;
    while fauna.view().ledger.nesting.broods < 2 {
        assert!(fauna.tick <= failed_at + 20, "no new brood before the short wait is out (tick {})", fauna.tick);
        step(&mut fauna, &mut flora);
    }
    assert_eq!(fauna.tick - 1, failed_at + 20, "the new brood begins retry_s after the failure");
}

/// **BELLWING-LIFE-FIX2: a fed resident mother raises her brood on nectar.** A lone holder (the
/// male rule off) over four crowns brimming with nectar, on her heuristic, every other body
/// still. Eggs of 0.05 and young of 0.2 `body_max` (two young: 0.3 `body_max` of growth over
/// a 900 s nestling time), so the brood needs more than the 0.075 `body_max` her reserve holds
/// above her floor after laying: the rest she must drink. A starve time of 120 s, a short share
/// of 0.1. By hand her gut clears at most ~3.8e-6 kg/s into her reserve, the schedule asks
/// 1.0e-6 kg/s: she can keep up, so within 3,000 s the brood fledges, two young, none failed,
/// and what she fed them exceeds what her reserve could spare at the hatch.
#[test]
fn a_fed_resident_mother_raises_her_brood_on_nectar() {
    let mut world = plain();
    let mut flora = flowers(&mut world, 4);
    let mut fauna = Fauna::new(config(4.0, |t| {
        t.brood_needs_male = false;
        t.egg_fraction = 0.05;
        t.fledge_fraction = 0.2;
        t.lay_wait_s = 1e9;
        t.brood_interval_s = 1e9;
        t.incubation_s = 1.0;
        t.nestling_s = 900.0;
        t.brood_starve_s = 120.0;
        t.feed_short_share = 0.1;
    }));
    let her = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
    drive_only(&mut fauna, &world, &[her]);
    let core = fauna.config().founder(BW).core;
    let mut spare_at_hatch = None;
    let mut paid_at_hatch = 0.0;
    let cap = cubarium_voxel::ticks_at_least_one(3000.0);
    for _ in 0..cap {
        fauna.step_with(&world, &mut flora, 1);
        let a = body(&fauna, her);
        if spare_at_hatch.is_none() && a.nesting.nest.is_some_and(|n| n.hatched) {
            spare_at_hatch = Some(a.reserve - 0.25 * core.reserve_cap * a.body);
            paid_at_hatch = fauna.view().ledger.nesting.paid_organic;
        }
        if fauna.view().ledger.nesting.fledged > 0 {
            break;
        }
    }
    let books = fauna.view().ledger.nesting;
    assert_eq!((books.broods, books.fledged, books.failed_unfed), (1, 2, 0), "the brood fledges, two young, none failed: {books:?}");
    let spare = spare_at_hatch.expect("fixture: the eggs hatched");
    let fed = books.paid_organic - paid_at_hatch;
    assert!(fed > spare, "the young were fed on nectar she drank: fed {fed} kg, her spare at the hatch {spare} kg");
}

/// A bare 21 × 21 world at 1 m: its sides are no multiple of the 5 m lookup cells, so the
/// grid's last cell on each axis would be a part-cell if the cells kept the asked size.
fn bare(topology: Topology) -> World {
    World::empty(VoxelConfig { width: 21, height: 8, depth: 21, voxel_m: 1.0, topology, seed: 3, ..VoxelConfig::default() })
}

/// **The flowering units and the claims are found across the seams.** On a 21 m torus the
/// shortest way from z 0.5 to z 17.0 is 0.5 + 21 − 17 = 4.5 m, back over the z seam, so a
/// unit there is within 5 m of a body at z 0.5; the same over the x seam. A claim of radius
/// 5 m centred at z 1.0 covers z 18.0 (4 m back over the seam) and not z 14.0 (8 m either
/// way). On a ring z has walls: z 17.0 is 16.5 m from z 0.5 and nothing is found.
#[test]
fn units_and_claims_are_found_across_the_seams() {
    let torus = bare(Topology::Torus);
    let unit = |x_m, z_m| Unit { x_m, z_m, stand: None };
    let mut scratch = Vec::new();

    let u = Units::of(&torus.view(), vec![unit(10.5, 17.0), unit(17.0, 10.5)], 5.0);
    assert_eq!(u.count_within(10.5, 0.5, 5.0, &mut scratch), 1, "the unit 4.5 m back over the z seam");
    assert_eq!(u.count_within(0.5, 10.5, 5.0, &mut scratch), 1, "the unit 4.5 m back over the x seam");
    let k = u.kth_within(10.5, 0.5, 1, 5.0, &mut scratch).expect("the unit over the z seam is the nearest");
    assert!((k - 4.5).abs() < 1e-9, "its distance is the wrapped one: {k}");

    let disc = |x_m, z_m| Disc { owner: 1, male: None, x_m, z_m, r_m: 5.0 };
    let claims = ClaimMap::of(&torus.view(), vec![disc(10.5, 1.0)], 0);
    assert_eq!(claims.at(10.5, 18.0).map(|d| d.owner), Some(1), "4 m back over the z seam is inside the claim");
    assert_eq!(claims.at(10.5, 14.0), None, "8 m either way is outside it");
    let claims = ClaimMap::of(&torus.view(), vec![disc(1.0, 10.5)], 0);
    assert_eq!(claims.at(18.0, 10.5).map(|d| d.owner), Some(1), "4 m back over the x seam is inside the claim");

    let ring = bare(Topology::Ring);
    let u = Units::of(&ring.view(), vec![unit(10.5, 17.0)], 5.0);
    assert_eq!(u.count_within(10.5, 0.5, 5.0, &mut scratch), 0, "a ring's z does not wrap");
    let claims = ClaimMap::of(&ring.view(), vec![disc(10.5, 1.0)], 0);
    assert_eq!(claims.at(10.5, 18.0), None, "nor does a claim reach over a ring's wall");
}

/// Soil across the whole depth at columns `xs`, rows 4 up to `top` (the plain floor's top is row
/// 3, its surface 1.0 m): a ridge, or with `top` 4 a one-voxel curb.
fn wall(world: &mut World, xs: std::ops::RangeInclusive<i64>, top: u32) {
    for z in 0..world.config().depth {
        for x in xs.clone() {
            for y in 4..=top {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
}

/// **BELLWING-DECLINE: a floater's way to a place follows the ground.** The seek, the flight
/// home and the flight to the nest held the body's own height (lift 0), so a hill or a one-voxel
/// lip on the line to the goal stopped it for good: on the planned 512 world four to five
/// seatless males and as many lone females lived side by side for six world days and no seat was
/// taken. Here a female holds the four crowns alone and a fed male 7 m off on the shortest way
/// (−x, round the 16 m ring) has, between him and her:
/// - a ridge 1.25 m over the floor (rows 4..=8, cols 20..=23) while he flies at 1 m over the
///   floor: level flight meets its face; climbing within his 2.5 m band clears it;
/// - a one-voxel curb (row 4, col 25) while he starts perched on the floor: skimming the floor
///   at lift 0 meets the curb's face.
///
/// The ridge spans the whole depth, so there is no way round it. Either way he must reach her
/// patch and take its seat within 60 s (about 9 m of flight at the 1 m/s cruise, with the climb).
#[test]
fn a_seatless_male_crosses_a_ridge_or_a_curb_to_a_lone_females_patch() {
    for (what, cols, top, y_m) in [("ridge", 20..=23, 8u32, 2.0), ("curb", 25..=25, 4u32, 1.0)] {
        let mut world = plain();
        let mut flora = flowers(&mut world, 4);
        wall(&mut world, cols, top);
        let mut fauna = Fauna::new(config(4.0, |t| {
            t.seek_m = 10.0;
            t.lay_wait_s = 1e9;
            t.brood_well_fed = 1000;
        }));
        let her = bellwing(&mut fauna, &world, middle(4), true, StartingStores::FULL);
        nest_step(&mut fauna, &world, &mut flora);
        assert!(body(&fauna, her).nesting.patch.is_some(), "fixture ({what}): she holds the crowns");
        let him = loop {
            let id = fauna.view().ledger.births;
            let ok = !is_female(id);
            let pose = Pose { x: if ok { middle(4) + 7.0 } else { PARK_X }, z: 1.0, heading_rad: 0.0, y_m: if ok { y_m } else { 2.0 } };
            assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::FULL }), "fixture ({what}): a male");
            if ok {
                break id;
            }
        };
        let perched = body(&fauna, him).mobility.mode == crate::MobilityMode::Perched;
        assert_eq!(perched, what == "curb", "fixture ({what}): perched on the floor only for the curb");
        drive_only(&mut fauna, &world, &[her, him]);
        for _ in 0..1200 {
            fauna.step_with(&world, &mut flora, 1);
            if body(&fauna, him).nesting.seat.is_some() {
                break;
            }
        }
        let b = body(&fauna, him);
        assert_eq!(b.nesting.seat, Some(her), "{what}: he crossed it and took her seat (he is at x {:.2} y {:.2})", b.pose.x, b.pose.y_m);
    }
}

/// **BELLWING-DECLINE: a sip is counted as its founder's nectar.** A hungry bellwing held feeding
/// over a crown (no claim anywhere: a claim needs far more units than there are) sips there; the
/// founder-by-food intake row the census reads as `nectar_kg` gains exactly what the layer's
/// nectar intake gains, it being the only eater of nectar in the scene. It read 0 before.
#[test]
fn a_bellwings_sips_are_booked_as_its_nectar() {
    let mut world = plain();
    let mut flora = flowers(&mut world, 1);
    let mut fauna = Fauna::new(config(1000.0, |_| {}));
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| s.species == Species::Bloomcrown).expect("fixture: the crown");
    let head = fv.profile_layers(s).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("a head");
    let (x, z, top) = ((f64::from(s.site.x) + 0.5) * 0.25, (f64::from(s.site.z) + 0.5) * 0.25, (head + 1) as f64 * 0.25);
    let id = fauna.view().ledger.births;
    let placed = (0..40).any(|k| {
        let pose = Pose { x, z, heading_rad: 0.0, y_m: top + 0.02 + 0.01 * f64::from(k) };
        fauna.apply(&world, Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::HUNGRY })
    });
    assert!(placed, "fixture: a bellwing over its crown");
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]).lifting(0.0))));
    fauna.body_mut(id).eating = true;
    for _ in 0..200 {
        fauna.step_with(&world, &mut flora, 1);
    }
    let l = &fauna.view().ledger;
    let nectar = crate::Food::Nectar.index();
    assert!(body(&fauna, id).last_bloom.is_some() && l.eaten_by_food[nectar] > 0.0, "fixture: it sipped");
    let booked = l.eaten_by_founder_food[BW.index()][nectar];
    assert!((booked - l.eaten_by_food[nectar]).abs() <= 1e-12 * l.eaten_by_food[nectar].max(1.0), "its nectar row {booked} is the layer's nectar intake {}", l.eaten_by_food[nectar]);
}

/// BIRTH-HITCHES: **the free patches with every radius read ahead on the pool are the serial
/// pass's**, disc for disc, at any split: a unit's radius reads the units alone. Three hundred
/// units scattered over a 21 m torus by a fixed stream, two claims held, a claim of five units
/// within 3 m, split into jobs of seven units on four threads.
#[test]
fn free_discs_read_ahead_on_the_pool_are_the_serial_passs() {
    let torus = bare(Topology::Torus);
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64 * 21.0
    };
    let list: Vec<Unit> = (0..300).map(|_| Unit { x_m: next(), z_m: next(), stand: None }).collect();
    let u = Units::of(&torus.view(), list, 3.0);
    let mut t = FaunaConfig::default().founders[BW.index()].nest.expect("the bellwing nests");
    t.patch_units = 5.0;
    t.patch_radius_m = 3.0;
    let held = [Disc { owner: 1, male: None, x_m: 4.0, z_m: 4.0, r_m: 2.0 }, Disc { owner: 2, male: Some(3), x_m: 15.0, z_m: 9.0, r_m: 2.5 }];
    let ring = torus.config().wrap_m();
    let serial = free_discs(&u, &t, &held, ring);
    assert!(serial.len() > 3, "fixture: the pass finds free patches ({})", serial.len());
    for threads in [2, 4] {
        assert_eq!(free_discs_split(&u, &t, &held, ring, threads, 7), serial, "{threads} threads");
    }
    assert_eq!(free_discs_on(&u, &t, &held, ring, 4), serial, "the shipped split");
}

/// BIRTH-HITCHES: **the flowering units read on the pool are the serial scan's**, in stand
/// order, at any split (six crowns in flower, jobs of one stand on three threads).
#[test]
fn units_read_on_the_pool_are_the_serial_scans() {
    let mut world = plain();
    let flora = flowers(&mut world, 6);
    let (view, fv) = (world.view(), flora.view());
    let serial = units(&view, &fv, 2.0);
    assert_eq!(serial.list.len(), 6, "fixture: one unit a crown");
    for threads in [2, 3] {
        assert_eq!(units_split(&view, &fv, 2.0, threads, 1).list, serial.list, "{threads} threads");
    }
}
