//! SUMMON-TESTS: the independent pass over SUMMON-READY + SUMMON-2 (readiness gates the summon).
//! Written from the requirements, not the implementation's output:
//! - a landed party and its provisions never make a world ready (colonists are not prey, the
//!   store's meat is not food in reach);
//! - a refused summon changes nothing; a ready summon lands the configured party once;
//! - the landing site is dry land and never within the clearance of a den or pack member,
//!   measured the short way round the ring;
//! - fruit is what hangs plus what sets at the plants' own rates, not a multiple of what hangs.
//!
//! Every knob the rule reads is set here (no shipped default pinned): the party is 2, not the
//! shipped 3, so a hard-coded party shows.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::readiness::{Part, Readiness};
use cubarium_voxel_colony::{self as colony, BioFood, LotKey};
use cubarium_voxel_fauna::{BodySpec, Command as FaunaCommand, Fauna, FaunaConfig, Food, Founder, Placed, ReadyKnobs, StartingStores};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const TOP: u32 = 2;
const W: u32 = 32; // 8 m round the ring
const D: u32 = 12; // 3 m deep
const DAYS: f64 = 2.0;
const PARTY: u32 = 2;
const PROVISION_DAYS: f64 = 5.0; // more than the whole need: counted anywhere, it would pass

fn vine() -> Face {
    Face::new(20, TOP + 1, 6, FaceDir::NegX)
}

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
    world.apply(WorldCommand::SetMaterial { x: 20, y: TOP + 1, z: 6, material: Material::Rock });
    world
}

fn knobs(k: &mut ReadyKnobs) {
    k.reach_m = 100.0; // the whole small world
    k.days = DAYS;
    k.prey_take = 0.5;
    k.prey_share = 0.5;
    k.fruit_share = 0.1;
    k.born_share = 0.0; // these fixtures test food and sites with placed animals
    k.site_step_m = 0.25;
    k.pack_clear_m = 2.0;
    k.prey_min_body_share = 0.0;
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.settlement.landing.party = PARTY;
    c.settlement.landing.provisions_days = PROVISION_DAYS;
    knobs(&mut c.settlement.landing.ready);
    c.settlement.store_organic = 1e9;
    let p = &mut c.founders[Founder::Colonist.index()];
    p.core.maintenance_per_s = 1e-3;
    p.yield_by_food[Food::Carrion.index()] = 0.5;
    p.yield_by_food[Food::Fruit.index()] = 0.5;
    c
}

/// A sim on the flat ring with a latticevine on the rock's west face holding `beads`, its set
/// rate `per_face_s` and its spur cycle `fruit_s` seconds; `world` lets a test change the ground.
fn sim_with(beads: f64, per_face_s: f64, fruit_s: f64, f: impl FnOnce(&mut World)) -> Sim {
    let mut world = world();
    f(&mut world);
    let mut fc = FloraConfig::default();
    fc.carrion_decomposition = 0.0;
    fc.latticevine.spread_cost = 1e12;
    fc.latticevine.sister_cost = 1e12;
    fc.latticevine.transpiration_m3_per_s = 0.0;
    fc.latticevine.fruit_s = fruit_s;
    fc.latticevine.fruit_per_face_s = per_face_s;
    fc.latticevine.pollination_floor = 1.0;
    let mut flora = Flora::new(fc);
    flora.seed_vine(&world, VineSeed { root: Site { x: 19, y: TOP, z: 6 }, first: vine(), reserve: 1e4, lineage: None }).expect("fixture: the vine roots");
    if beads > 0.0 {
        assert!(flora.set_spur(vine(), SpurPhase::Fruit, beads), "fixture: the face in fruit");
    }
    let mut sim = Sim::new(world, flora, Fauna::new(config()), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn sim(beads: f64) -> Sim {
    sim_with(beads, 0.0, 1e12, |_| {})
}

/// The party's meat over `DAYS` days, hand-derived from the colonist's upkeep: body × upkeep ×
/// day ÷ meat yield, per colonist.
fn need(s: &Sim) -> f64 {
    let p = s.fauna().config().founder(Founder::Colonist);
    let day_s = s.world().config().day.day_s();
    p.core.body_max * p.core.maintenance_per_s * day_s / p.yield_by_food[Food::Carrion.index()] * f64::from(PARTY) * DAYS
}

fn place(s: &mut Sim, f: Founder, x: u32, z: u32) -> u64 {
    match s.edit(|e| e.place_animal(f, At::Face { x, y: TOP, z }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: a {f:?} body: {other:?}"),
    }
}

/// Grazers spread over the ring until half their meat (`prey_take`) covers `want`.
fn graze(s: &mut Sim, want: f64) {
    graze_from(s, want, 1);
}

/// [`graze`] on the columns from `x0` east (to `x = 30`).
fn graze_from(s: &mut Sim, want: f64, x0: u32) {
    let (mut n, mut meat) = (0u32, 0.0);
    while 0.5 * meat < want {
        let id = place(s, Founder::Browser, x0 + (n * 7) % (31 - x0), 1 + (n / 4) % 10);
        meat += s.fauna().view().animal(id).unwrap().organic();
        n += 1;
        assert!(n < 300, "fixture: grazers enough");
    }
}

fn parts(r: &Readiness) -> Vec<Part> {
    r.short.iter().map(|s| s.part).collect()
}

fn colonists(s: &Sim) -> usize {
    s.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).count()
}

fn store_meat(s: &Sim) -> f64 {
    colony::state(s.fauna()).stores.0.iter().map(|st| st.lot(LotKey::Bio(BioFood::Meat)).map_or(0.0, |h| h.stock.qty())).sum()
}

fn one_party_provisions(s: &Sim) -> f64 {
    need(s) / DAYS * PROVISION_DAYS
}

fn dist(s: &Sim, a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dz) = s.world().config().wrap_m().delta(a, b);
    dx.hypot(dz)
}

/// Req 1–2: colonists are not prey, and the provisions in their store are not food in reach.
/// A no-prey world with fruit for the whole need stays "short of prey" after a dev landing
/// whose store holds more meat than the whole need. (Dev spawn still lands the party.)
#[test]
fn a_landed_party_and_its_provisions_never_make_a_world_ready() {
    let n = need(&sim(0.0));
    let mut s = sim(n);
    let before = s.readiness();
    assert_eq!(parts(&before), vec![Part::Prey], "fixture: only prey short: {before:?}");
    let (first, count) = s.land([4.0, f64::from(TOP + 1) * V, 1.5], None).expect("the dev spawn lands");
    assert!(first.is_some() && count == PARTY, "dev spawn lands the party knob's {PARTY}: {count}");
    assert!(store_meat(&s) > n, "fixture: the store holds more meat than the whole need");
    let after = s.readiness();
    assert_eq!((after.prey, after.prey_animals), (0.0, 0), "colonists or their store counted as prey: {after:?}");
    assert!((after.fruit - before.fruit).abs() <= 1e-12 * n, "the store's meat counted as fruit: {after:?}");
    assert!(!after.ready && parts(&after) == vec![Part::Prey], "{after:?}");
}

/// Req 4: a refused summon (a world short of prey), asked twice, lands nobody, places no store
/// and books no provisions.
#[test]
fn a_refused_summon_changes_nothing() {
    let n = need(&sim(0.0));
    let mut s = sim(n);
    let ids: Vec<u64> = s.fauna().view().animals.iter().map(|a| a.id).collect();
    for _ in 0..2 {
        let err = s.summon().expect_err("not ready: refused");
        assert!(err.contains("prey"), "{err}");
    }
    let st = colony::state(s.fauna());
    assert_eq!(s.fauna().view().animals.iter().map(|a| a.id).collect::<Vec<_>>(), ids, "a refused summon changed the bodies");
    assert!(st.stores.0.is_empty(), "a refused summon placed a store");
    assert_eq!(st.ledger.landed_in.organic, 0.0, "a refused summon booked provisions");
}

/// Req 4: a ready summon lands the configured party with one party's provisions; a second
/// summon on the same world does not land a second party or book more provisions.
#[test]
fn a_summon_lands_the_configured_party_once() {
    let n = need(&sim(0.0));
    let mut s = sim(0.2 * n);
    graze(&mut s, n);
    assert!(s.readiness().ready, "fixture: ready");
    let (_, _, count) = s.summon().expect("a ready world summons");
    assert_eq!((count, colonists(&s)), (PARTY, PARTY as usize), "the party knob's {PARTY}");
    let want = one_party_provisions(&s);
    assert!((store_meat(&s) - want).abs() < 1e-9 * want, "one party's provisions: {} of {want}", store_meat(&s));
    let again = s.summon();
    assert!(!matches!(again, Ok((_, _, c)) if c > 0), "a second summon landed another party: {again:?}");
    assert_eq!(colonists(&s), PARTY as usize, "colonists after a second summon");
    assert!((store_meat(&s) - want).abs() < 1e-9 * want, "provisions after a second summon: {} of {want}", store_meat(&s));
    let landed = colony::state(s.fauna()).ledger.landed_in.organic;
    assert!((landed - want).abs() < 1e-9 * want, "booked landings {landed} of one party's {want}");
}

/// Req 3: the chosen site is dry land. Free water stands on every column west of x = 16; every
/// site scores the same (the reach covers the world), so a site check that ignored water would
/// land in the first column scanned, under water.
#[test]
fn the_landing_site_is_dry_land() {
    let n = need(&sim(0.0));
    let wet = |w: &mut World| {
        for z in 0..D {
            for x in 0..16 {
                assert!(w.apply(WorldCommand::AddWater { x, y: TOP + 1, z, volume_m3: V * V * V }) > 0.0, "fixture: water at ({x}, {z})");
            }
        }
    };
    let mut s = sim_with(0.2 * n, 0.0, 1e12, wet);
    graze_from(&mut s, n, 16);
    let r = s.readiness();
    let site = r.site.expect("dry land east of the water");
    let (x, z) = ((site[0] / V).floor() as i64, (site[2] / V).floor() as u32);
    let view = s.world().view();
    let y = view.surface_y(x, z).expect("a column");
    assert!(view.is_support(x, y, z) && !(view.water_depth_m(x, y, z) > 0.0), "site {site:?} is under {} m of water", view.water_depth_m(x, y, z));
    assert!(x >= 16, "site column {x} is in the flooded west");
    let (_, first, _) = s.summon().expect("ready");
    let a = s.fauna().view().animal(first.unwrap()).unwrap().pose;
    assert!(dist(&s, (a.x, a.z), (site[0], site[2])) < 1.0, "landed at {:?}, not the judged dry site {site:?}", (a.x, a.z));
}

/// Req 3: no site within the clearance of a den or a pack member, measured round the ring. The
/// prey sits just across the seam from the den, so the best site for food is inside the
/// clearance; a straight-line (unwrapped) distance would put it 7 m away and choose it.
#[test]
fn no_site_within_the_pack_clearance_even_across_the_seam() {
    let mut s = sim(0.0);
    let clear = 2.0;
    let mut c = s.fauna().config().clone();
    let k = &mut c.settlement.landing.ready;
    k.reach_m = 1.0;
    k.fruit_share = 0.0; // the site is chosen for prey alone
    k.pack_clear_m = clear;
    s.fauna_mut().replace_config(c).expect("fixture: knobs");
    for z in [5, 6, 7] {
        place(&mut s, Founder::Browser, W - 2, z);
    }
    let unpacked = s.readiness();
    let near = unpacked.site.expect("fixture: a site");
    assert!(unpacked.prey_animals > 0, "fixture: without the pack the site is by the prey: {unpacked:?}");
    let den = Site { x: 1, y: TOP, z: 6 };
    let world = s.world().clone();
    assert!(s.fauna_mut().apply(&world, FaunaCommand::FoundPack { den, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 }), "fixture: a Veilhound pack");
    let den_m = ((f64::from(den.x) + 0.5) * V, (f64::from(den.z) + 0.5) * V);
    assert!(dist(&s, den_m, (near[0], near[2])) < clear, "fixture: the prey's best site is inside the den's clearance across the seam");
    let mut keep_off: Vec<(f64, f64)> = s.fauna().view().animals.iter().filter(|a| a.pack.is_some()).map(|a| (a.pose.x, a.pose.z)).collect();
    assert!(!keep_off.is_empty(), "fixture: pack members");
    keep_off.push(den_m);
    let r = s.readiness();
    let site = r.site.expect("fixture: clear ground remains east of the den");
    for &p in &keep_off {
        assert!(dist(&s, (site[0], site[2]), p) >= clear, "site {site:?} is {:.2} m from a den or member at {p:?}", dist(&s, (site[0], site[2]), p));
    }
    assert_eq!(r.prey_animals, 0, "no clear site reaches the prey across the seam: {r:?}");
    assert!(!r.ready);
}

/// Req 2: fruit is what hangs plus what the plants set at their own rate over the horizon — not
/// a multiple of what hangs by horizon ÷ hang time — and counts at the colonist's fruit yield
/// against its meat yield. A vine face with 0.4 beads, a 60 s spur cycle and a set rate r:
/// over H seconds it holds 0.4 + r·H (pollination floor 1), at fruit yield ÷ meat yield.
#[test]
fn fruit_is_what_hangs_plus_its_set_rate_not_a_multiple_of_hang_time() {
    let beads = 0.4;
    let read = |rate: f64, days: f64, y_fruit: f64| {
        let mut s = sim_with(beads, rate, 60.0, |_| {});
        let mut c = s.fauna().config().clone();
        c.settlement.landing.ready.days = days;
        c.founders[Founder::Colonist.index()].yield_by_food[Food::Fruit.index()] = y_fruit;
        s.fauna_mut().replace_config(c).expect("fixture: knobs");
        let h = days * s.world().config().day.day_s();
        (s.readiness(), h)
    };
    // No set rate: the beads count once, whatever the horizon.
    let (short, _) = read(0.0, 1.0, 0.5);
    let (long, _) = read(0.0, 20.0, 0.5);
    assert!((short.fruit - beads).abs() < 1e-9 && (long.fruit - beads).abs() < 1e-9, "beads {beads}: counted {} over 1 day, {} over 20", short.fruit, long.fruit);
    assert!((long.fruit_standing - beads).abs() < 1e-9, "{long:?}");
    // A set rate: linear in the horizon.
    let rate = 1e-5;
    let (r, h) = read(rate, 3.0, 0.5);
    assert!((r.fruit - (beads + rate * h)).abs() < 1e-9, "fruit {} for {beads} + {rate}·{h}", r.fruit);
    // Fruit worth half of meat to a colonist counts half.
    let (half, _) = read(0.0, 1.0, 0.25);
    assert!((half.fruit - 0.5 * beads).abs() < 1e-9, "fruit at half the meat yield: {}", half.fruit);
}
