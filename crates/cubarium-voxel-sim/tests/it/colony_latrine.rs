//! LATRINE, the implementer's checks (Wrysk, 2026-10-26: colonists hold their waste and go at a
//! latrine, else off away from camp, else where they stand; at least once a game day). Every
//! expectation is derived from the knobs and bodies each case sets, never from a shipped default:
//! - a colonist holds its waste (nothing reaches the ground while it is not due);
//! - due, it goes at a latrine: the bowel's whole content reaches the soil at the latrine's pit,
//!   and every layer's books close;
//! - with no latrine it goes off away from camp, at least `away_m` from the store; with no such
//!   ground in reach, where it stands;
//! - holding anything for `max_hold_days` it goes however little it holds;
//! - a fuller stomach makes the need due sooner;
//! - urgent, it drops its job to go;
//! - a save keeps the bowel, its clock and the urge; a save from before them loads with empty
//!   bowels and no urge.

use ciborium::Value;
use cubarium_voxel::statecodec::{decode_prefix, encode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{BuildingKind, Job, JobKind, ReliefKind, Urge};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, SettlementConfig};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig, saved};

const V: f64 = 0.25;
const W: u32 = 64;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
const Z: u32 = 6;

/// The knobs every case reads, set here.
struct Setup {
    /// The day, seconds (the day clock off: always noon).
    day_s: f64,
    threshold_body: f64,
    max_hold_days: f64,
    urgent_after_s: f64,
    away_m: f64,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup { day_s: 1e6, threshold_body: 5e-4, max_hold_days: 1.0, urgent_after_s: 1e5, away_m: 3.0 }
    }
}

const GUT_VOID_S: f64 = 1.0;
const USE_S: f64 = 1.0;
const HOLD_S: f64 = 1e5;

fn sim_with(s: &Setup) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, length_min: s.day_s / 60.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.latrine.max_hold_days = s.max_hold_days;
    k.latrine.urgent_after_s = s.urgent_after_s;
    k.latrine.hold_s = HOLD_S;
    k.latrine.use_s = USE_S;
    k.latrine.away_m = s.away_m;
    k.latrine.users = 1;
    // CISTERN-2: thirst runs on the day clock, and some cases here shrink the day to under a
    // second; the latrine is this fixture's subject, so its colonists never thirst.
    k.thirst.on = false;
    let mut config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    config.life.gut_void_s = GUT_VOID_S;
    let b = &mut config.founders[Founder::Colonist.index()].bowel;
    assert!(b.holds, "fixture: the colonist holds its waste");
    b.threshold_body = s.threshold_body;
    b.spread = 0.0;
    b.age_drop = 0.0;
    b.capacity_x = 1e6;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn colonist(sim: &mut Sim, x: u32, stomach: f64) -> u64 {
    sim.spawn_colonist_arriving(At::Face { x, y: TOP, z: Z }, 0.0, 1.0, stomach).expect("a colonist")
}

fn body(sim: &Sim, id: u64) -> cubarium_voxel_fauna::Animal {
    *sim.fauna().view().animals.iter().find(|a| a.id == id).expect("the colonist stands")
}

fn urge(sim: &Sim, id: u64) -> Urge {
    colony::urge(sim.fauna(), id).expect("a colonist's urge")
}

fn job(sim: &Sim, id: u64) -> Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

fn closes(sim: &Sim, when: &str) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "{when}");
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn litter(sim: &Sim, s: Site) -> f64 {
    sim.flora().view().ground_at(s).map_or(0.0, |g| g.litter)
}

/// One relief: the tick, what the bowel held just before it, and where the body stood then.
struct Went {
    tick: u64,
    held: cubarium_voxel_flora::Taken,
    site: Site,
    how: ReliefKind,
}

/// Step until colonist `id` has gone once (at most `max` ticks), checking the books every tick.
fn until_it_goes(sim: &mut Sim, id: u64, max: u32) -> Went {
    let mut before = body(sim, id);
    for _ in 0..max {
        sim.step();
        closes(sim, "every tick");
        let now = body(sim, id);
        if before.bowel.organic > 0.0 && now.bowel.organic == 0.0 {
            // The receipt is read the tick after the commit.
            sim.step();
            let how = urge(sim, id).last.expect("its relief is recorded").how;
            return Went { tick: sim.world().tick(), held: before.bowel, site: now.site, how };
        }
        before = now;
    }
    panic!("colonist {id} never went in {max} ticks: bowel {:?}, urge {:?}, job {:?}", body(sim, id).bowel, urge(sim, id), job(sim, id));
}

/// **It holds its waste**: with a threshold it never reaches (and no daily limit within the run),
/// its bowel grows void by void and nothing reaches the ground: the animal layer deposits nothing.
#[test]
fn a_colonist_holds_its_waste_while_it_is_not_due() {
    let mut sim = sim_with(&Setup { threshold_body: 1e3, ..Setup::default() });
    let me = colonist(&mut sim, 8, 1.0);
    let voids = 5;
    for _ in 0..(voids * (GUT_VOID_S * 20.0) as u32 + 1) {
        sim.step();
    }
    let a = body(&sim, me);
    assert!(a.bowel.organic > 0.0, "the gut's voids went into the bowel: {:?}", a.bowel);
    assert_eq!(sim.fauna().view().ledger.deposited_organic_out, 0.0, "nothing reached the ground");
    assert!(urge(&sim, me).due_since.is_none(), "not due: {:?}", urge(&sim, me));
    assert!(urge(&sim, me).level > 0.0 && urge(&sim, me).level < 1.0);
    closes(&sim, "holding");
}

/// **Due, it goes at the latrine**: the bowel's whole content (organic, mineral, energy) reaches
/// the soil at the latrine's pit, its relief is recorded as a latrine visit, the bowel is empty,
/// and every layer's books close every tick.
#[test]
fn due_it_goes_at_the_latrine_and_the_pit_gets_its_whole_bowel() {
    let mut sim = sim_with(&Setup::default());
    let me = colonist(&mut sim, 8, 1.0);
    let pit = [14, TOP, Z];
    colony::place_building(sim.fauna_mut(), BuildingKind::Latrine, pit, Vec::new(), 0.0).expect("a latrine");
    let site = Site { x: pit[0], y: pit[1], z: pit[2] };
    let went = until_it_goes(&mut sim, me, 4000);
    assert_eq!(went.how, ReliefKind::Latrine);
    let g = sim.flora().view().ground_at(site).expect("the pit's face holds it").clone();
    // The flora has stepped once since the deposit: litter decomposes, so allow the decay of a
    // tick, never a gain.
    assert!(g.litter <= went.held.organic * (1.0 + 1e-12) && g.litter >= went.held.organic * (1.0 - 1e-3), "pit litter {} of {:?}", g.litter, went.held);
    assert!(body(&sim, me).bowel.organic == 0.0);
    let threshold = sim.fauna().config().founder(Founder::Colonist).bowel.threshold(&body(&sim, me));
    // Its body changes a little meanwhile (upkeep), and the threshold with it.
    assert!(went.held.organic >= threshold * 0.95, "it went once its bowel reached its threshold ({} of {threshold})", went.held.organic);
    closes(&sim, "after the latrine");
}

/// **With no latrine, off away from camp**: it goes on dry ground at least `away_m` from the
/// store it stood beside, and the waste is there.
#[test]
fn with_no_latrine_it_goes_at_least_away_m_from_the_store() {
    let setup = Setup { away_m: 4.0, ..Setup::default() };
    let mut sim = sim_with(&setup);
    let me = colonist(&mut sim, 8, 1.0);
    let store_at = ground(8, Z);
    colony::place_store(sim.fauna_mut(), store_at, V, 100.0).expect("a store");
    let went = until_it_goes(&mut sim, me, 6000);
    assert_eq!(went.how, ReliefKind::Away);
    let face = [(f64::from(went.site.x) + 0.5) * V, (f64::from(went.site.z) + 0.5) * V];
    let mut dx = (face[0] - store_at[0]).abs();
    dx = dx.min(f64::from(W) * V - dx);
    let d = dx.hypot(face[1] - store_at[2]);
    // It stood within reach of its spot, which is at least `away_m` off: reach is the slack.
    let reach = sim.fauna().config().settlement.reach_m;
    assert!(d + reach * 1.5 >= setup.away_m, "it went {d} m from the store (away {})", setup.away_m);
    assert!(litter(&sim, went.site) > 0.0, "the waste is where it stood");
    closes(&sim, "after going away");
}

/// **No place in reach: where it stands**: with `away_m` beyond the world, no latrine and a
/// store beside it, it goes where it stands (not an accident).
#[test]
fn with_nowhere_to_go_it_goes_where_it_stands() {
    let mut sim = sim_with(&Setup { away_m: 1e3, ..Setup::default() });
    let me = colonist(&mut sim, 8, 1.0);
    colony::place_store(sim.fauna_mut(), ground(8, Z), V, 100.0).expect("a store");
    let went = until_it_goes(&mut sim, me, 4000);
    assert_eq!(went.how, ReliefKind::Here);
    assert!(litter(&sim, went.site) > 0.0);
    closes(&sim, "after going where it stood");
}

/// **At least once a game day**: with a threshold it never reaches, it goes by the
/// `max_hold_days` game-day deadline. Its daily stages allow time to arrive and use the latrine.
#[test]
fn holding_anything_for_a_day_it_goes_however_little_it_holds() {
    let day_s = 30.0;
    let mut sim = sim_with(&Setup { day_s, threshold_body: 1e3, max_hold_days: 1.0, ..Setup::default() });
    let me = colonist(&mut sim, 8, 1.0);
    colony::place_building(sim.fauna_mut(), BuildingKind::Latrine, [10, TOP, Z], Vec::new(), 0.0).expect("a latrine");
    // The first tick its bowel holds anything.
    let mut first = None;
    for _ in 0..200 {
        sim.step();
        if body(&sim, me).bowel.organic > 0.0 {
            first = Some(sim.world().tick());
            break;
        }
    }
    let first = first.expect("fixture: its bowel began to hold");
    let went = until_it_goes(&mut sim, me, 4000);
    let day = (day_s * 20.0) as u64;
    // The daily stages run before the deadline; allow one game tick for the receipt.
    assert!(went.tick <= first + day + 1, "went at {}, past the daily deadline from {first}", went.tick);
    let threshold = sim.fauna().config().founder(Founder::Colonist).bowel.threshold(&body(&sim, me));
    assert!(went.held.organic < threshold, "it held less than its threshold");
    assert_eq!(went.how, ReliefKind::Latrine);
}

/// **A fuller stomach brings the need sooner**: two worlds alike but for the colonist's stomach on
/// arrival, its reserve low enough that digestion is not held back by the reserve's room; the
/// fuller one digests more, its gut voids more, so its need is due first.
#[test]
fn a_fuller_stomach_makes_the_need_due_sooner() {
    let due_at = |stomach: f64| {
        let mut sim = sim_with(&Setup { threshold_body: 2e-3, ..Setup::default() });
        let me = sim.spawn_colonist_arriving(At::Face { x: 8, y: TOP, z: Z }, 0.0, 0.2, stomach).expect("a colonist");
        for _ in 0..20_000 {
            sim.step();
            if let Some(t) = urge(&sim, me).due_since {
                return t;
            }
        }
        panic!("stomach {stomach}: never due");
    };
    let (full, light) = (due_at(1.0), due_at(0.4));
    assert!(full < light, "a full stomach due at {full}, a light one at {light}");
}

/// **Urgent, it drops its job**: a colonist kept walking between two far columns, whose need is
/// urgent the moment it is due (`urgent_after_s` 0), leaves its walk short of the column it walks
/// to, and goes.
#[test]
fn urgent_it_drops_its_job_to_go() {
    let mut sim = sim_with(&Setup { urgent_after_s: 0.0, ..Setup::default() });
    let me = colonist(&mut sim, 8, 1.0);
    colony::place_building(sim.fauna_mut(), BuildingKind::Latrine, [12, TOP, Z], Vec::new(), 0.0).expect("a latrine");
    let mut target = 40u32;
    for _ in 0..6000 {
        let before = job(&sim, me);
        if before.kind == JobKind::Idle && urge(&sim, me).due_since.is_none() {
            target = if target == 40 { 8 } else { 40 };
            colony::set_job(sim.fauna_mut(), me, Job::walk_to(target, Z)).expect("a walk");
        }
        let before = job(&sim, me);
        sim.step();
        let after = job(&sim, me);
        if before.kind == JobKind::WalkTo && after.kind != JobKind::WalkTo && urge(&sim, me).due_since.is_some() {
            let x = body(&sim, me).pose.x / V;
            let mut gap = (x - (f64::from(target) + 0.5)).abs();
            gap = gap.min(f64::from(W) - gap);
            assert!(gap > 2.0, "it left the walk {gap} columns short of column {target}: not an arrival");
            sim.step();
            assert_eq!(job(&sim, me).kind, JobKind::Relieve, "and goes");
            return;
        }
    }
    panic!("never dropped a walk to go: {:?}", urge(&sim, me));
}

/// **A save keeps the bowel, its clock and the urge**: mid-hold, a save and its load give back
/// the same bowel, the same age it began to hold, the same threshold and the same urge.
#[test]
fn a_save_round_trip_keeps_the_bowel_threshold_and_urge() {
    let mut sim = sim_with(&Setup { threshold_body: 1e-4, urgent_after_s: 1e5, ..Setup::default() });
    let me = colonist(&mut sim, 8, 1.0);
    // The first tick it is due, holding: before it has gone.
    for _ in 0..4000 {
        sim.step();
        if urge(&sim, me).due_since.is_some() && body(&sim, me).bowel.organic > 0.0 {
            break;
        }
    }
    let (a, u) = (body(&sim, me), urge(&sim, me));
    assert!(a.bowel.organic > 0.0 && u.due_since.is_some(), "fixture: due and holding: {u:?}");
    let back = saved::decode_fauna(&sim.fauna().save()).expect("its own save loads");
    let b = *back.view().animals.iter().find(|x| x.id == me).expect("the colonist is back");
    assert_eq!((b.bowel, b.bowel_since), (a.bowel, a.bowel_since));
    let bowel = back.config().founder(Founder::Colonist).bowel;
    assert_eq!(bowel.threshold(&b), sim.fauna().config().founder(Founder::Colonist).bowel.threshold(&a));
    assert_eq!(colony::urge(&back, me), Some(u));
}

/// Every map entry keyed `names` removed, anywhere in `v`.
fn strip(v: &mut Value, names: &[&str]) {
    match v {
        Value::Map(m) => {
            m.retain(|(k, _)| !k.as_text().is_some_and(|t| names.contains(&t)));
            for (_, x) in m.iter_mut() {
                strip(x, names);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| strip(x, names)),
        _ => {}
    }
}

/// **A save from before the bowel loads**: the animal save without any `bowel` or `bowel_since`
/// field and the colony's without `urge` load; the colonist's bowel is empty, its urge none, and
/// it holds its waste again from there on (its lineage's table is today's).
#[test]
fn a_save_from_before_the_bowel_loads_with_empty_bowels() {
    let mut sim = sim_with(&Setup { threshold_body: 1e3, ..Setup::default() });
    let me = colonist(&mut sim, 8, 1.0);
    for _ in 0..100 {
        sim.step();
    }
    assert!(body(&sim, me).bowel.organic > 0.0, "fixture: it holds something");
    let core = sim.fauna().save_core_only();
    let full = sim.fauna().save();
    let exts = cubarium_voxel_fauna::read_trailer(&full[core.len()..]).expect("fixture: the trailer");
    let (mut v, rest): (Value, &[u8]) = decode_prefix(&core).expect("a named envelope");
    strip(&mut v, &["bowel", "bowel_since", "bowel_accidents"]);
    let mut old = encode(&v);
    old.extend_from_slice(rest);
    let exts: Vec<(String, Vec<u8>)> = exts
        .into_iter()
        .map(|(n, blob)| {
            if n != colony::SAVE_NAME {
                return (n, blob);
            }
            let (mut v, rest): (Value, &[u8]) = decode_prefix(&blob).expect("a named colony payload");
            strip(&mut v, &["urge"]);
            let mut b = encode(&v);
            b.extend_from_slice(rest);
            (n, b)
        })
        .collect();
    old.extend(cubarium_voxel_fauna::trailer(&exts));
    let back = saved::decode_fauna(&old).expect("an older save loads");
    let b = *back.view().animals.iter().find(|x| x.id == me).expect("the colonist is back");
    assert_eq!(b.bowel, cubarium_voxel_flora::Taken::default(), "an older save's bowel is empty");
    assert_eq!(colony::urge(&back, me), Some(Urge::default()));
    assert!(back.config().founder(Founder::Colonist).bowel.holds, "the colonist's lineage holds its waste on today's table");
}

/// A short game day cannot be extended by the time spent using a latrine.
#[test]
fn daily_deadline_interrupts_latrine_use() {
    let day_s = USE_S / 2.0;
    let mut sim = sim_with(&Setup { day_s, threshold_body: 1e3, ..Setup::default() });
    let me = colonist(&mut sim, 8, 1.0);
    colony::place_building(sim.fauna_mut(), BuildingKind::Latrine, [8, TOP, Z], Vec::new(), 0.0).unwrap();
    for _ in 0..40 {
        sim.step();
        if body(&sim, me).bowel.organic > 0.0 {
            let first = sim.world().tick();
            let went = until_it_goes(&mut sim, me, 20);
            assert!(went.tick <= first + (day_s * 20.0) as u64 + 1);
            assert_eq!(went.how, ReliefKind::Accident);
            return;
        }
    }
    panic!("fixture: no held waste");
}

/// Daily due is counted backward from the deadline, including a clamped start.
#[test]
fn daily_due_backs_up_from_the_deadline() {
    let mut sim = sim_with(&Setup { threshold_body: 1e3, ..Setup::default() });
    let me = colonist(&mut sim, 8, 0.0);
    let mut a = body(&sim, me);
    a.bowel.mineral = 0.01;
    a.bowel_since = 1000;
    let mut config = sim.fauna().config().clone();
    config.settlement.latrine.urgent_after_s = 2.0; // game seconds
    config.settlement.latrine.hold_s = 3.0; // game seconds
    let day_s = 10.0; // game seconds
    let due = SettlementConfig::ticks(day_s - 2.0 - 3.0, cubarium_voxel_fauna::TICK_HZ);
    for elapsed in [0, due - 1, due, due + 1] {
        a.age_ticks = a.bowel_since + elapsed;
        let u = colony::needs::urge(&a, &config, day_s, 2000 + elapsed, false, Urge::default());
        assert_eq!(u.due_since.is_some(), elapsed >= due);
    }
    config.settlement.latrine.urgent_after_s = day_s * 2.0;
    a.age_ticks = a.bowel_since;
    assert!(colony::needs::urge(&a, &config, day_s, 2000, false, Urge::default()).due_since.is_some());
    a.bowel = Default::default();
    assert!(colony::needs::urge(&a, &config, day_s, 2000, false, Urge::default()).due_since.is_none());
}
