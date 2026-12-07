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
    female.nesting.patch = Some(Patch { x_m: 2.5, z_m: 1.0, r_m: 1.0, low_s: 0.0, male: Some(m_id) });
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
            fauna.body_mut(holder).nesting.patch = Some(Patch { x_m: 0.5 * (x0 + x1), z_m: z0, r_m: 1.5, low_s: 0.0, male: None });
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
    fauna.body_mut(holder).nesting.patch = Some(Patch { x_m: 0.5 * (x0 + x1), z_m: z0, r_m: 1.5, low_s: 0.0, male: None });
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
