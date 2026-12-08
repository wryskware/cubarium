//! SUMMON-READY (implementer's checks; the independent pass is a test-author's): the readiness
//! report on hand-built worlds, and the summon it unlocks.
//!
//! Every knob the rule reads is set here, so no shipped default is pinned: a reach that covers
//! the whole small world, a 10-minute day, the colonist's upkeep and its meat and fruit yields
//! (equal, so a unit of fruit is a unit of meat), a vine that sets no new fruit (its standing
//! beads count once), a pack clearance and no least prey body unless a test sets them. The need is the party's meat over `DAYS` days from
//! the provision sizing the landing uses (`colony::provisions_per_colonist`).

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::readiness::{self, Part};
use cubarium_voxel_colony::{self as colony, BioFood, LotKey};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Food, Founder, Placed, StartingStores};
use cubarium_voxel_flora::{CropPhase, Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, PlantStage, Site, Species, SpurPhase, VineSeed};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const TOP: u32 = 2;
const W: u32 = 32;
const D: u32 = 12;
const DAYS: f64 = 2.0;
const PREY_TAKE: f64 = 0.5;
const PREY_SHARE: f64 = 0.5;
const FRUIT_SHARE: f64 = 0.1;
const PARTY: u32 = 3;

fn world() -> World {
    let day = DayClock { mode: DayMode::Off, length_min: 10.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: D, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    // The vine's rock.
    world.apply(WorldCommand::SetMaterial { x: 20, y: TOP + 1, z: 6, material: Material::Rock });
    world
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let l = &mut c.settlement.landing;
    l.party = PARTY;
    l.provisions_days = 1.5;
    l.ready.reach_m = 100.0;
    l.ready.days = DAYS;
    l.ready.prey_take = PREY_TAKE;
    l.ready.prey_share = PREY_SHARE;
    l.ready.fruit_share = FRUIT_SHARE;
    l.ready.born_share = 0.0; // these fixtures test food and sites with placed animals
    l.ready.site_step_m = 1.0;
    l.ready.pack_clear_m = 2.0;
    l.ready.prey_min_body_share = 0.0;
    // These fixtures test the landing gates with grown grazers a lone hunter can take.
    c.settlement.wood_meat.strike.power = 0.5;
    c.settlement.store_organic = 1e9;
    let p = &mut c.founders[Founder::Colonist.index()];
    // Upkeep high enough that one grazer's meat is a small part of the need.
    p.core.maintenance_per_s = 1e-3;
    p.yield_by_food[Food::Carrion.index()] = 0.5;
    p.yield_by_food[Food::Fruit.index()] = 0.5;
    c
}

/// A sim on the flat world with a latticevine on the rock's west face holding `beads` of fruit.
fn sim(beads: f64) -> Sim {
    let world = world();
    let mut fc = FloraConfig::default();
    fc.carrion_decomposition = 0.0;
    fc.latticevine.spread_cost = 1e12;
    fc.latticevine.sister_cost = 1e12;
    fc.latticevine.transpiration_m3_per_s = 0.0;
    fc.latticevine.fruit_s = 1e12;
    fc.latticevine.fruit_per_face_s = 0.0;
    let mut flora = Flora::new(fc);
    let face = Face::new(20, TOP + 1, 6, FaceDir::NegX);
    flora.seed_vine(&world, VineSeed { root: Site { x: 19, y: TOP, z: 6 }, first: face, reserve: 1e4, lineage: None }).expect("fixture: the vine roots");
    if beads > 0.0 {
        assert!(flora.set_spur(face, SpurPhase::Fruit, beads), "fixture: the face in fruit");
    }
    let mut sim = Sim::new(world, flora, Fauna::new(config()), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

/// The party's meat over `DAYS` days, from the landing's own sizing.
fn need(sim: &Sim) -> f64 {
    colony::provisions_per_colonist(sim.fauna().config(), sim.world().config().day.day_s()) * f64::from(PARTY) * DAYS
}

fn place(sim: &mut Sim, f: Founder, x: u32, z: u32) -> u64 {
    match sim.edit(|e| e.place_animal(f, At::Face { x, y: TOP, z }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: a {f:?} body: {other:?}"),
    }
}

/// Grazers placed until `PREY_TAKE` of their meat is at least `want`; their count.
fn graze_until(sim: &mut Sim, want: f64) -> usize {
    let mut n = 0;
    let mut meat = 0.0;
    while PREY_TAKE * meat < want {
        let id = place(sim, Founder::Browser, 2 + (n as u32 % 28), 2 + (n as u32 / 28) % 8);
        meat += sim.fauna().view().animal(id).unwrap().organic();
        n += 1;
        assert!(n < 200, "fixture: grazers enough");
    }
    n
}

fn parts(r: &readiness::Readiness) -> Vec<Part> {
    r.short.iter().map(|s| s.part).collect()
}

#[test]
fn no_prey_is_not_ready_and_says_prey() {
    let mut s = sim(0.0);
    let fruit = need(&s); // fruit for the whole need: only prey can fall short
    s = sim(fruit);
    let r = s.readiness();
    assert!(!r.ready, "{r:?}");
    assert_eq!(parts(&r), vec![Part::Prey], "{r:?}");
    assert!(r.why().contains("prey"), "{}", r.why());
    assert!((r.fruit - fruit).abs() < 1e-9 * fruit, "fruit counted {} of {fruit}", r.fruit);
}

#[test]
fn prey_without_fruit_says_fruit() {
    let mut s = sim(0.0);
    let n = need(&s);
    graze_until(&mut s, n);
    let r = s.readiness();
    assert!(!r.ready);
    assert_eq!(parts(&r), vec![Part::Fruit], "{r:?}");
    assert!(r.why().contains("fruit"), "{}", r.why());
}

#[test]
fn enough_of_both_is_ready_and_too_little_food_overall_is_not() {
    // Prey for just its share and fruit for just its share: each part passes, the total fails.
    let probe = sim(0.0);
    let n = need(&probe);
    let mut s = sim(FRUIT_SHARE * n * 1.01);
    graze_until(&mut s, PREY_SHARE * n * 1.01);
    let r = s.readiness();
    assert!(r.prey + r.fruit < n, "fixture: one grazer's meat is small against the need ({r:?})");
    assert_eq!(parts(&r), vec![Part::Food], "{r:?}");
    assert!(!r.ready && r.why().contains("food"), "{}", r.why());
    // Enough of both.
    let mut s = sim(FRUIT_SHARE * n * 1.01);
    graze_until(&mut s, n);
    let r = s.readiness();
    assert!(r.ready, "{r:?}: {}", r.why());
    assert!(r.short.is_empty() && r.why().is_empty());
    assert!(r.prey >= PREY_SHARE * n && r.fruit >= FRUIT_SHARE * n && r.prey + r.fruit >= n, "{r:?}");
    assert!(r.site.is_some());
}

#[test]
fn carcasses_and_colonist_hunters_do_not_count_as_prey() {
    let probe = sim(0.0);
    let n = need(&probe);
    let mut s = sim(n);
    let before = s.readiness();
    // A carcass pool with many times the need.
    assert!(s.flora_mut().deposit_recycled(Site { x: 10, y: TOP, z: 6 }, Deposit { kind: DepositKind::Carrion, organic: 100.0 * n, mineral: 1.0, energy: 100.0 }));
    // A lineage that hunts colonists, if the roster has one.
    let threat = Founder::ALL.into_iter().find(|&f| f != Founder::Colonist && s.fauna().config().founder(f).active_hunter().is_some_and(|h| h.hunts(Founder::Colonist)));
    if let Some(f) = threat {
        let id = place(&mut s, f, 12, 6);
        assert!(!readiness::huntable(s.fauna().config(), s.fauna().view().animal(id).unwrap()));
    }
    let after = s.readiness();
    assert_eq!(after.prey, 0.0, "{after:?}");
    assert_eq!(after.prey_animals, 0);
    assert_eq!(parts(&after), parts(&before));
    assert!(!after.ready);
}

#[test]
fn summon_lands_the_party_with_provisions_and_refuses_while_not_ready() {
    let probe = sim(0.0);
    let n = need(&probe);
    // Not ready: refused in the check's words, nothing lands.
    let mut s = sim(n);
    let err = s.summon().unwrap_err();
    assert!(err.contains("prey"), "{err}");
    assert_eq!(colonists(&s), 0);
    // Ready: the party, its store and its provisions.
    graze_until(&mut s, n);
    let (r, first, count) = s.summon().expect("a ready world summons");
    assert!(r.ready && first.is_some());
    assert_eq!(count, PARTY);
    assert_eq!(colonists(&s), PARTY as usize);
    let st = colony::state(s.fauna());
    assert_eq!(st.stores.0.len(), 1, "the landing's store");
    let meat = st.stores.0[0].lot(LotKey::Bio(BioFood::Meat)).map_or(0.0, |h| h.stock.qty());
    let want = colony::provisions_per_colonist(s.fauna().config(), s.world().config().day.day_s()) * 1.5 * f64::from(PARTY);
    assert!((meat - want).abs() < 1e-9 * want, "provisions {meat} of {want}");
    // Landed near the judged site.
    let site = r.site.unwrap();
    let a = s.fauna().view().animal(first.unwrap()).unwrap().pose;
    let (dx, dz) = s.world().config().wrap_m().delta((site[0], site[2]), (a.x, a.z));
    assert!(dx.hypot(dz) < 2.0, "landed {:?} for the site {site:?}", (a.x, a.z));
}

fn colonists(s: &Sim) -> usize {
    s.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).count()
}

/// Changes the readiness knobs on a running sim.
fn set_ready(s: &mut Sim, f: impl FnOnce(&mut cubarium_voxel_fauna::ReadyKnobs)) {
    let mut c = s.fauna().config().clone();
    f(&mut c.settlement.landing.ready);
    s.fauna_mut().replace_config(c).expect("fixture: the knobs");
}

/// The ready fixture: grazers for the whole need and fruit for its share.
fn ready_sim() -> Sim {
    let n = need(&sim(0.0));
    let mut s = sim(FRUIT_SHARE * n * 1.01);
    graze_until(&mut s, n);
    assert!(s.readiness().ready, "fixture: ready before the pack");
    s
}

/// Four hand-built huntable bodies with food comfortably over every requirement.
fn grown_sim() -> (Sim, Vec<u64>) {
    let n = need(&sim(0.0));
    let mut s = sim(n);
    set_ready(&mut s, |k| k.born_share = 0.5);
    let ids: Vec<_> = (0..4)
        .map(|i| place(&mut s, Founder::Browser, 2 + i * 6, 2))
        .collect();
    for &id in &ids {
        let mut a = s.fauna_mut().body_mut(id);
        a.body = n / PREY_TAKE;
        a.reserve = 0.0;
        a.reproduction.native = false;
        a.mother = None;
    }
    (s, ids)
}

#[test]
fn a_placed_only_herd_is_refused_as_founders_even_when_food_passes() {
    let (mut s, ids) = grown_sim();
    // Ancestry alone is not birth: dev calves and founding families can have a mother.
    s.fauna_mut().body_mut(ids[1]).mother = Some(ids[0]);
    let r = s.readiness();
    assert!(
        r.prey >= PREY_SHARE * r.need
            && r.fruit >= FRUIT_SHARE * r.need
            && r.prey + r.fruit >= r.need,
        "fixture: food passes: {r:?}"
    );
    assert!(!r.ready);
    assert_eq!(parts(&r), vec![Part::Born]);
    assert_eq!(
        (r.born_animals, r.huntable_animals, r.born_share),
        (0, 4, 0.5)
    );
    assert!(
        r.why().contains(
            "herds are still the founders (0 of 4 huntable animals born here; 50% needed)"
        ),
        "{}",
        r.why()
    );
    assert!(s.summon().unwrap_err().contains("founders"));
    assert_eq!(colonists(&s), 0);
}

#[test]
fn the_same_herd_with_enough_born_bodies_is_ready() {
    let (mut s, ids) = grown_sim();
    let before = s.readiness();
    for &id in &ids[..3] {
        // Hatchlings have no mother id, but their shared birth constructor sets native.
        s.fauna_mut().body_mut(id).reproduction.native = true;
    }
    let r = s.readiness();
    assert_eq!(
        (r.prey, r.fruit),
        (before.prey, before.fruit),
        "birth changes no food"
    );
    assert_eq!(
        (r.born_animals, r.huntable_animals, r.born_share),
        (3, 4, 0.5)
    );
    assert!(r.ready && r.short.is_empty() && r.why().is_empty(), "{r:?}");
    assert_eq!(s.summon().expect("grown herd unlocks summoning").2, PARTY);
}

#[test]
fn the_born_share_passes_at_the_boundary_and_fails_below_it() {
    let (mut s, ids) = grown_sim();
    for &id in &ids[..2] {
        s.fauna_mut().body_mut(id).reproduction.native = true;
    }
    assert!(s.readiness().ready, "exactly half meets a half threshold");
    set_ready(&mut s, |k| k.born_share = 0.5001);
    let r = s.readiness();
    assert!(!r.ready);
    assert_eq!(parts(&r), vec![Part::Born]);
    let short = r.short[0];
    assert_eq!(
        (short.have, short.want, short.have_days, short.want_days),
        (0.5, 0.5001, 0.0, 0.0)
    );
    set_ready(&mut s, |k| k.born_share = 0.25);
    s.fauna_mut().body_mut(ids[1]).reproduction.native = false;
    assert!(
        s.readiness().ready,
        "the threshold is tunable: one of four meets a quarter"
    );
}

#[test]
fn no_huntable_bodies_has_zero_born_share_and_is_not_ready() {
    let mut s = sim(0.0);
    set_ready(&mut s, |k| {
        k.days = 0.0; // isolate the birth gate from food
        k.born_share = 0.25;
    });
    // Bodies excluded by huntable never dilute or satisfy the share.
    for f in [Founder::Colonist, Founder::Bellwing] {
        let id = place(&mut s, f, 4, 4);
        s.fauna_mut().body_mut(id).reproduction.native = true;
    }
    let r = s.readiness();
    assert!(!r.ready);
    assert_eq!((r.born_animals, r.huntable_animals), (0, 0));
    assert_eq!(parts(&r), vec![Part::Born]);
    assert_eq!(r.short[0].have, 0.0);
    set_ready(&mut s, |k| k.born_share = 0.0);
    assert!(
        s.readiness().ready,
        "zero explicitly disables the gate even on a bare world"
    );
}

#[test]
fn the_born_share_counts_huntable_bodies_outside_the_landing_reach() {
    let (mut s, ids) = grown_sim();
    set_ready(&mut s, |k| {
        k.reach_m = 0.1;
        k.days = 0.0; // isolate world-wide birth share from local food
        k.born_share = 0.5;
    });
    let a = *s.fauna().view().animal(ids[0]).unwrap();
    let at = [a.pose.x, f64::from(TOP + 1) * V, a.pose.z];
    s.fauna_mut().body_mut(ids[0]).reproduction.native = true;
    let r = readiness::report_at(s.world(), s.flora(), s.fauna(), PARTY, at);
    assert_eq!(
        r.prey_animals, 1,
        "fixture: only the born body is within reach"
    );
    assert_eq!((r.born_animals, r.huntable_animals), (1, 4));
    assert_eq!(parts(&r), vec![Part::Born]);
    // An out-of-reach birth completes the half; site food is unchanged.
    s.fauna_mut().body_mut(ids[3]).reproduction.native = true;
    let r = readiness::report_at(s.world(), s.flora(), s.fauna(), PARTY, at);
    assert_eq!(r.prey_animals, 1);
    assert_eq!((r.born_animals, r.huntable_animals), (2, 4));
    assert!(r.ready, "{r:?}");
}

#[test]
fn no_site_near_a_pack_and_says_so_when_none_is_clear() {
    let mut s = ready_sim();
    let den = Site { x: 4, y: TOP, z: 6 };
    let world = s.world().clone();
    assert!(
        !s.fauna_mut().found_group(&world, den, Founder::Chorister, StartingStores::FULL, 0.0, 2).is_empty(),
        "fixture: a Veilhound pack"
    );
    let members: Vec<(f64, f64)> = s.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Chorister)).map(|a| (a.pose.x, a.pose.z)).collect();
    assert!(!members.is_empty(), "fixture: the pack's members");
    let den_m = ((f64::from(den.x) + 0.5) * V, (f64::from(den.z) + 0.5) * V);
    let clear = 2.0;
    set_ready(&mut s, |k| k.pack_clear_m = clear);
    let r = s.readiness();
    assert!(r.pack_excluded > 0, "sites near the pack are left out: {r:?}");
    let site = r.site.expect("a clear site on the far side");
    let wrap = s.world().config().wrap_m();
    for &(x, z) in members.iter().chain([&den_m]) {
        let (dx, dz) = wrap.delta((site[0], site[2]), (x, z));
        assert!(dx.hypot(dz) >= clear, "site {site:?} is {} m from a den or member at {:?}", dx.hypot(dz), (x, z));
    }
    // A clearance wider than the world: no site, and the report says why.
    set_ready(&mut s, |k| k.pack_clear_m = 100.0);
    let r = s.readiness();
    assert!(!r.ready && r.site.is_none(), "{r:?}");
    assert_eq!(parts(&r), vec![Part::Pack], "{r:?}");
    assert!(r.why().contains("Veilhound den or pack"), "{}", r.why());
    assert!(s.summon().is_err());
}

#[test]
fn prey_is_what_a_colonist_can_hunt_flyers_and_small_bodies_out() {
    let mut s = sim(0.0);
    let grazer = place(&mut s, Founder::Browser, 6, 6);
    let flyer = place(&mut s, Founder::Bellwing, 10, 6);
    let a = *s.fauna().view().animal(grazer).unwrap();
    let mut c = s.fauna().config().clone();
    let colonist_body = c.founder(Founder::Colonist).core.body_max;
    let fb = s.fauna().view().animal(flyer).unwrap();
    c.settlement.landing.ready.prey_min_body_share = 0.0;
    assert!(!readiness::huntable(&c, fb), "a flyer never counts, whatever its size");
    assert!(readiness::huntable(&c, &a));
    c.settlement.landing.ready.prey_min_body_share = 0.99 * a.body / colonist_body;
    assert!(readiness::huntable(&c, &a), "a body just over the least counts");
    c.settlement.landing.ready.prey_min_body_share = 1.01 * a.body / colonist_body;
    assert!(!readiness::huntable(&c, &a), "a body just under the least does not");
    // And the report counts by the same rule.
    let before = s.readiness();
    assert_eq!(before.prey_animals, 1, "only the grazer: {before:?}");
    set_ready(&mut s, |k| k.prey_min_body_share = 1.01 * a.body / colonist_body);
    let after = s.readiness();
    assert_eq!((after.prey_animals, after.prey), (0, 0.0), "{after:?}");
}

/// A mature fruit stand from the flora's own placement, and a species table with a hand-set
/// crop cycle: flower 100 s, hang 300 s, rest 600 s (a 1,000 s cycle), a 4-unit crop with an
/// unvisited set of a quarter (1 unit), full at 2 visits.
fn crop_fixture() -> (cubarium_voxel_flora::SpeciesConfig, cubarium_voxel_flora::Stand) {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    flora.place_plant(&world, Species::Bloomcrown, Site { x: 6, y: TOP, z: 6 }, PlantStage::Mature).expect("fixture: a stand");
    let mut st = flora.view().stands[0];
    st.profile_stage = st.profile_stage.max(1);
    st.fruit = 0.0;
    st.fruit_rest_s = 0.0;
    st.fruit_age_s = 0.0;
    st.crop = Default::default();
    let mut sc = flora.config().species(Species::Bloomcrown).clone();
    sc.fruit_per_s = 1e-3;
    sc.fruit_cap = 4.0;
    sc.flower_s = 100.0;
    sc.fruit_drop_s = 300.0;
    sc.fruit_rest_s = 600.0;
    sc.pollination_floor = 0.25;
    sc.pollination_visits = 2.0;
    (sc, st)
}

#[test]
fn stand_fruit_is_what_hangs_plus_the_crops_set_within_the_horizon() {
    let (sc, mut st) = crop_fixture();
    // Bare and adult: flowers open at once, set at 100 s, then every 1,000 s: 100, 1,100, 2,100.
    assert!((readiness::stand_fruit(&sc, &st, 2_500.0) - 3.0).abs() < 1e-9);
    assert!((readiness::stand_fruit(&sc, &st, 50.0) - 0.0).abs() < 1e-9, "no set within 50 s");
    // Hanging 2 with 1 still to make, 100 s into its 300 s hang: the next set is at
    // 200 + 600 + 100 = 900 s, then 1,900 s.
    st.crop.phase = CropPhase::Fruit;
    st.crop.to_make = 1.0;
    st.fruit = 2.0;
    st.fruit_age_s = 100.0;
    assert!((readiness::stand_fruit(&sc, &st, 2_500.0) - 5.0).abs() < 1e-9);
    // Standing fruit is counted once, not multiplied by the horizon over its hang time.
    assert!((readiness::stand_fruit(&sc, &st, 850.0) - 3.0).abs() < 1e-9);
    // In flower with full visits, closing in 50 s: a full crop (4), then 1,050 s and 2,050 s.
    st = crop_fixture().1;
    st.crop.phase = CropPhase::Flower;
    st.crop.flower_left_s = 50.0;
    st.crop.visits = 2;
    assert!((readiness::stand_fruit(&sc, &st, 2_500.0) - 6.0).abs() < 1e-9);
    // A juvenile sets nothing new: only what hangs.
    st = crop_fixture().1;
    st.profile_stage = 0;
    st.fruit = 0.5;
    assert!((readiness::stand_fruit(&sc, &st, 2_500.0) - 0.5).abs() < 1e-9);
}

#[test]
fn face_fruit_is_its_beads_plus_the_long_run_set_while_awake() {
    let s = sim(0.3);
    let face = Face::new(20, TOP + 1, 6, FaceDir::NegX);
    let f = *s.flora().view().cover.face(face).expect("fixture: the covered face");
    let mut vc = s.flora().config().latticevine.clone();
    vc.fruit_per_face_s = 1e-4;
    vc.pollination_floor = 0.5;
    let h = 1_000.0;
    assert!((readiness::face_fruit(&vc, &f, false, h) - (0.3 + 0.5 * 1e-4 * h)).abs() < 1e-9);
    assert!((readiness::face_fruit(&vc, &f, true, h) - 0.3).abs() < 1e-9, "a dormant vine sets nothing new");
}
