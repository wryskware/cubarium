//! J-WOOD-MEAT-TESTS: the independent test pass on fell, hunt and butcher and the colonist's
//! strike (`design/colony-p1-plan-2026-10-21.md` §2.3.4-5, §7.6, the J-WOOD-MEAT row). Each
//! expectation comes from the plan or the knob docs, not from today's output:
//! - a colonist's strike runs the predators' machine: a strike, then windup + thrust +
//!   recovery before the next (never one per tick); armour scales a landed hit by
//!   `1 - armour`; a prey that always dodges is never wounded;
//! - its keyed draws give the same strikes, hits and dodges at 1 and 4 threads;
//! - the colony strike's table is read by nothing but a colony strike: with no hunt designated,
//!   a Veilhound hunting a grazer or a colonist runs the same under any colony strike knobs;
//! - a carcass's carrion is the meat the colony took + the carrion left + what the scavengers
//!   ate (decay off), with a scavenger eating the pool the colony butchers;
//! - a felled stand's wood lies at the stump in loads of at most `wood_load`; a fell whose stand
//!   went during the work takes nothing and closes its designation;
//! - a save taken mid-strike loads with the strike.
//!
//! Tiny flat dry worlds, the day clock off, every number that matters set here.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{jobs, place_store, state, BioFood, Blocked, DesignationKind, LotKey, Phase, Status};
use cubarium_voxel_fauna::{Animal, BodySpec, Fauna, FaunaConfig, Founder, Hunter, Placed, StrikePhase};
use cubarium_voxel_flora::{Flora, FloraConfig, PlantPlaced, PlantStage, Site, Species};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;
const V: f64 = 0.25;

fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 12,
        depth: d,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=SUPPORT_Y {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn sim_with(world: World, flora: FloraConfig, config: FaunaConfig, threads: usize) -> Sim {
    Sim::new(world, Flora::new(flora), Fauna::new(config), SimConfig { threads, overlap: false, water_every: 1 }, None)
}

fn place(sim: &mut Sim, founder: Founder, x: u32, z: u32, fullness: f64) -> u64 {
    match sim.edit(|e| e.place_animal(founder, At::Face { x, y: SUPPORT_Y, z }, BodySpec { fullness: Some(fullness), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("{founder:?}: {other:?}"),
    }
}

/// Give body `id` its lineage's heuristic controller (a placed body has none: it stands).
fn drive(sim: &mut Sim, id: u64, founder: Founder) {
    let teachers = sim.fauna().config().teachers;
    assert!(sim.fauna_mut().set_controller(id, cubarium_voxel_fauna::heuristic(founder, teachers)), "a controller for {founder:?}");
}

fn body(sim: &Sim, id: u64) -> Option<Animal> {
    sim.fauna().view().animals.iter().find(|a| a.id == id).copied()
}

fn closes(sim: &Sim, t: u64) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert!(r.out_of(1e-9).is_none(), "tick {t}: {:?}", r.out_of(1e-9));
}

/// The strike machine's knobs, short and explicit: 4 windup ticks, 5 thrust ticks, 10 recovery.
fn short_strike(config: &mut FaunaConfig, power: f64) {
    let s = &mut config.settlement.wood_meat.strike;
    s.power = power;
    s.windup_s = 0.2;
    s.lunge_s = 0.25;
    s.recovery_s = 0.5;
}

/// A grazer that neither hunkers nor heals, with the dodge `agility × 1 × 1 × 1` (every
/// awareness 1, no rear aspect, no condition floor), and `armour`.
fn plain_grazer(config: &mut FaunaConfig, agility: f64, armour: f64) {
    let g = &mut config.founders[Founder::Browser.index()];
    g.hunker.enabled = false;
    g.agility = agility;
    g.armour = armour;
    let p = &mut config.predation;
    p.wound_heal_per_s = 0.0;
    p.awareness_sensed = 1.0;
    p.awareness_unaware = 1.0;
    p.awareness_walking = 1.0;
    p.awareness_resting = 1.0;
    p.awareness_cropping = 1.0;
    p.awareness_asleep = 1.0;
    p.dodge_rear_aspect = 1.0;
    p.dodge_condition_floor = 1.0;
}

/// A colonist facing a grazer 5 cells (1.25 m) away on +x, the grazer designated for hunting.
fn hunt_scene(mut config: FaunaConfig, threads: usize) -> (Sim, u64, u64) {
    // Exercise the strike machine even for deliberately impossible hits.
    config.settlement.orders.danger_allow = 1.0;
    config.founders[Founder::Colonist.index()].temperament.amplitude.bold = 0.0;
    let mut sim = sim_with(flat_world(32, 12), FloraConfig::default(), config, threads);
    let colonist = sim.spawn_colonist(At::Face { x: 8, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    let grazer = place(&mut sim, Founder::Browser, 13, 6, 1.0);
    // REACH-GATES-2: a hunt is taken only with a store for its meat on the hunter's ground.
    cubarium_voxel_colony::place_store(sim.fauna_mut(), [3.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
    jobs::hunt::designate(sim.fauna_mut(), grazer).expect("a hunt designation");
    (sim, colonist, grazer)
}

/// The colonist's tally: (strikes, hits, dodges).
fn tally(sim: &Sim) -> (u64, u64, u64) {
    let l = sim.fauna().view().ledger;
    let k = Founder::Colonist.index();
    (l.strikes_by_founder[k] as u64, l.hits_by_founder[k] as u64, l.dodges_by_founder[k] as u64)
}

/// **Cadence and armour.** A colonist asks for a strike every tick it is close (the hunt
/// job's rule), but the machine starts one only when none is running or recovering: from one
/// start to the next is at least windup + thrust + recovery ticks (less the tick the windup's
/// last and the thrust's first share, and one of slack): 17 ticks here. A strike every tick, or
/// one restarted in its recovery (8 ticks apart), breaks it.
/// Every landed hit adds `power × (S_colonist / S_prey) × (1 − armour)` to the wound (the
/// knob's own formula), here with armour 0.5 and no healing.
#[test]
fn a_colonists_strikes_keep_the_machines_cadence_and_armour_halves_each_hit() {
    let mut config = FaunaConfig::default();
    short_strike(&mut config, 0.02);
    plain_grazer(&mut config, 0.0, 0.5);
    let (windup, lunge, recovery) = (Hunter::ticks(0.2), Hunter::ticks(0.25), Hunter::ticks(0.5));
    assert_eq!((windup, lunge, recovery), (4, 5, 10), "the test's own tick arithmetic");
    let (mut sim, colonist, grazer) = hunt_scene(config, 1);
    let mut per_hit = Vec::new();
    let mut starts = Vec::new();
    let ticks = 400u64;
    for t in 0..ticks {
        let (c0, g0) = (body(&sim, colonist).expect("the colonist"), body(&sim, grazer).expect("the grazer lives"));
        let (strikes0, hits0, _) = tally(&sim);
        sim.step();
        if tally(&sim).0 > strikes0 {
            assert_eq!(tally(&sim).0, strikes0 + 1, "tick {t}: one strike starts at a time");
            starts.push(t);
        }
        closes(&sim, t);
        let g1 = body(&sim, grazer).expect("the grazer lives (the hits are small)");
        let hits1 = tally(&sim).1;
        assert!(hits1 <= hits0 + 1, "tick {t}: one colonist lands at most one hit a tick");
        if hits1 == hits0 + 1 {
            let cfg = sim.fauna().config();
            let want = 0.02 * (cfg.founder(Founder::Colonist).size(c0.body) / cfg.founder(Founder::Browser).size(g0.body)) * (1.0 - 0.5);
            per_hit.push((t, g1.wound - g0.wound, want));
        } else {
            assert_eq!(g1.wound, g0.wound, "tick {t}: no hit, no wound (healing is off)");
        }
    }
    let (strikes, hits, dodges) = tally(&sim);
    eprintln!("cadence: strikes {strikes} hits {hits} dodges {dodges} over {ticks} ticks; per hit {per_hit:?}");
    let gap = u64::from(windup + lunge + recovery - 2);
    for w in starts.windows(2) {
        assert!(w[1] - w[0] >= gap, "strikes started at ticks {} and {}: under {gap} ticks apart (windup, thrust, recovery)", w[0], w[1]);
    }
    assert!(hits >= 3, "the machine repeats: {hits} hits");
    assert!(hits <= strikes, "a hit is a strike's");
    assert_eq!(dodges, 0, "agility 0 never dodges");
    for (t, got, want) in per_hit {
        assert!((got - want).abs() <= 1e-6 * want, "tick {t}: a hit wounded {got}, armour 0.5 gives {want}");
    }
}

/// **The dodge applies.** A grazer whose dodge chance is 1 (agility 1, every other factor
/// 1) dodges every strike that reaches it: dodges are booked, no hit lands, it is unhurt,
/// though one landed hit would kill it.
#[test]
fn a_grazer_that_always_dodges_is_never_wounded_by_a_colonist() {
    let mut config = FaunaConfig::default();
    short_strike(&mut config, 1e3);
    plain_grazer(&mut config, 1.0, 0.0);
    let (mut sim, _colonist, grazer) = hunt_scene(config, 1);
    for t in 0..400 {
        sim.step();
        closes(&sim, t);
    }
    let (strikes, hits, dodges) = tally(&sim);
    eprintln!("dodge: strikes {strikes} hits {hits} dodges {dodges}");
    assert!(dodges >= 1, "its strikes reached the grazer and were dodged: strikes {strikes}, dodges {dodges}");
    assert_eq!(hits, 0, "none landed");
    assert_eq!(body(&sim, grazer).expect("the grazer lives").wound, 0.0, "unhurt");
}

/// **Keyed draws.** The same hunt with a half-chance dodge at 1 and at 4 threads: the same
/// strikes, hits and dodges on the same ticks, and the same wound (the dodge's draw is keyed
/// by seed, striker, prey and tick, never a thread's stream). The run must hold both a dodge
/// and a hit, or it proves nothing.
#[test]
fn colonist_strikes_resolve_the_same_at_one_and_four_threads() {
    let mut config = FaunaConfig::default();
    short_strike(&mut config, 0.02);
    plain_grazer(&mut config, 0.5, 0.0);
    let run = |threads: usize| {
        let (mut sim, _c, grazer) = hunt_scene(config.clone(), threads);
        let mut trace = Vec::new();
        for _ in 0..400 {
            sim.step();
            let (s, h, d) = tally(&sim);
            trace.push((s, h, d, body(&sim, grazer).map(|g| g.wound)));
        }
        trace
    };
    let one = run(1);
    let four = run(4);
    let (s, h, d, _) = *one.last().unwrap();
    eprintln!("threads: strikes {s} hits {h} dodges {d}");
    assert!(h >= 1 && d >= 1, "the run holds a hit ({h}) and a dodge ({d})");
    for (t, (a, b)) in one.iter().zip(&four).enumerate() {
        assert_eq!(a.0, b.0, "tick {t}: strikes at 1 vs 4 threads");
        assert_eq!(a.1, b.1, "tick {t}: hits");
        assert_eq!(a.2, b.2, "tick {t}: dodges");
        let (wa, wb) = (a.3.unwrap_or(f64::NAN), b.3.unwrap_or(f64::NAN));
        assert!((wa - wb).abs() <= 1e-12 || (wa.is_nan() && wb.is_nan()), "tick {t}: wound {wa} vs {wb}");
    }
}

/// **The colony strike is a colony job's only.** With no hunt designated, a hungry Veilhound
/// beside a grazer, and one beside a colonist, run tick for tick the same under the default
/// colony strike and under one changed in every field: the wild machine, and a colonist being
/// hunted, never read the colony's table. Each run must hold a wild strike, or it proves
/// nothing.
#[test]
fn the_colony_strike_knobs_change_nothing_without_a_hunt() {
    let mut odd = FaunaConfig::default();
    {
        let s = &mut odd.settlement.wood_meat.strike;
        s.power = 77.0;
        s.reach_length_fraction = 9.0;
        s.band_height_fraction = 3.0;
        s.hand_forward_length_fraction = 2.0;
        s.windup_s = 0.05;
        s.lunge_s = 0.05;
        s.recovery_s = 0.05;
        s.cost_s = 0.0;
    }
    for prey in [Founder::Browser, Founder::Colonist] {
        let run = |config: FaunaConfig| {
            let mut sim = sim_with(flat_world(32, 12), FloraConfig::default(), config, 1);
            let hound = place(&mut sim, Founder::Chorister, 8, 6, 0.0);
            drive(&mut sim, hound, Founder::Chorister);
            let p = if prey == Founder::Colonist {
                sim.spawn_colonist(At::Face { x: 12, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist")
            } else {
                let p = place(&mut sim, prey, 10, 6, 1.0);
                drive(&mut sim, p, prey);
                p
            };
            let mut trace = Vec::new();
            for _ in 0..300 {
                sim.step();
                let v = sim.fauna().view();
                trace.push(format!("{:?} {:?}", v.animals, (v.ledger.strikes_by_founder, v.ledger.hits_by_founder, v.ledger.deaths_by_cause)));
            }
            let strikes = sim.fauna().view().ledger.strikes_by_founder[Founder::Chorister.index()];
            (trace, strikes, hound, p)
        };
        let (a, strikes, ..) = run(FaunaConfig::default());
        let (b, ..) = run(odd.clone());
        eprintln!("wild {prey:?}: Veilhound strikes {strikes}");
        assert!(strikes >= 1, "{prey:?}: the Veilhound struck ({strikes})");
        for (t, (x, y)) in a.iter().zip(&b).enumerate() {
            assert!(x == y, "{prey:?}, tick {t}: the colony strike knobs changed a run with no hunt");
        }
    }
}

/// **A carcass's carrion is accounted for.** A grazer killed on its face stays as its dead body
/// (REMAINS: its record holds its matter); a hungry Veilhound (a carrion eater; colonists taken
/// off its prey list here, so it only scavenges) eats from it while a colonist butchers it,
/// wildlife first. With carrion decay off, every tick: the body as it died = the meat the colony
/// took (`from_fauna`) + the carrion left (on the body, and on the ground once its record ends)
/// + what the animals' mouths took. Each cut is at most one carried load (`carry_load`). Both
/// must have eaten, or it proves nothing.
#[test]
fn a_carcass_is_meat_taken_plus_carrion_left_plus_what_scavengers_ate() {
    let mut flora = FloraConfig::default();
    flora.carrion_decomposition = 0.0;
    let mut config = FaunaConfig::default();
    config.founders[Founder::Chorister.index()].hunter.as_mut().expect("a hunter").prey[Founder::Colonist.index()] = false;
    let mut sim = sim_with(flat_world(32, 12), flora, config, 1);
    let grazer = place(&mut sim, Founder::Browser, 12, 6, 1.0);
    sim.edit(|e| cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, grazer, 1.0, Founder::Colonist));
    assert!(body(&sim, grazer).is_none(), "the grazer is dead");
    let pool = |sim: &Sim| {
        sim.flora().view().ground.iter().map(|g| g.carrion).sum::<f64>() + sim.fauna().view().remains.iter().map(|r| r.held.organic).sum::<f64>()
    };
    let pool0 = pool(&sim);
    let on_body = sim.fauna().view().remains.iter().find(|r| r.id == grazer).map_or(0.0, |r| r.held.organic);
    assert!(pool0 > 0.0 && (on_body - pool0).abs() < 1e-12, "the carcass is its dead body: {on_body} of {pool0}");
    let load = pool0 / 6.0;
    let eaten = |sim: &Sim| sim.fauna().view().ledger.eaten_carrion_by_founder.iter().sum::<f64>();
    let eaten0 = eaten(&sim);
    let hound = place(&mut sim, Founder::Chorister, 12, 8, 0.0);
    drive(&mut sim, hound, Founder::Chorister);
    let colonist = sim.spawn_colonist(At::Face { x: 4, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    set_meat_load(&mut sim, colonist, load);
    // FOOD-STAPLE-3: work is paced per unit of the cut; three seconds for each one here.
    sim.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 3.0 / load;
    let store = place_store(sim.fauna_mut(), [2.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
    let d = jobs::butcher::designate(sim.fauna_mut(), grazer).expect("a butcher designation");
    for t in 0..1200 {
        sim.step();
        closes(&sim, t);
        let taken = cubarium_voxel_colony::ledger(sim.fauna()).from_fauna.organic;
        let scavenged = eaten(&sim) - eaten0;
        let left = pool(&sim);
        assert!((pool0 - (taken + left + scavenged)).abs() < 1e-9, "tick {t}: pool {pool0} vs taken {taken} + left {left} + eaten {scavenged}");
        if let Some((_, _, carry, _)) = cubarium_voxel_colony::colonist(sim.fauna(), colonist) {
            let held = carry.load.as_ref().map_or(0.0, |h| h.stock.qty());
            assert!(held <= load + 1e-12, "tick {t}: a cut of {held} over the load {load}");
        }
        if state(sim.fauna()).designations.get(d).is_some_and(|d| d.status == Status::Done) && left <= 1e-9 {
            break;
        }
    }
    let taken = cubarium_voxel_colony::ledger(sim.fauna()).from_fauna.organic;
    let scavenged = eaten(&sim) - eaten0;
    let stored = state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(BioFood::Meat))).map_or(0.0, |h| h.stock.qty());
    eprintln!("carrion: pool {pool0}, colony took {taken} (stored {stored}), scavengers {scavenged}, left {}", pool(&sim));
    assert!(taken > 0.0, "the colony cut meat");
    assert!(scavenged > 0.0, "the scavenger ate from the same pool");
    assert_eq!(state(sim.fauna()).designations.get(d).map(|d| d.status), Some(Status::Done), "the butcher designation is done once the pool is spent");
}

/// **Wood at the stump in loads.** A stand whose wood is 3.5 loads is laid as four loose items
/// at its site — three of `wood_load`, one of half — summing to what the colony booked off the
/// plants (read the tick the stand falls, before any haul).
#[test]
fn a_felled_stands_wood_lies_at_the_stump_in_loads_of_at_most_wood_load() {
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.fell_s = 0.2;
    let mut sim = sim_with(flat_world(32, 12), FloraConfig::default(), config, 1);
    let site = Site { x: 12, y: SUPPORT_Y, z: 6 };
    let stand = match sim.edit(|e| e.place_plant(Species::Bloomcrown, At::Face { x: site.x, y: site.y, z: site.z }, PlantStage::Mature)) {
        Ok(PlantPlaced::Stand { id }) => id,
        other => panic!("a stand: {other:?}"),
    };
    let wood = sim.flora().view().stand_at(site).expect("standing").wood;
    let load = wood / 3.5;
    sim.fauna_mut().config_mut().settlement.wood_meat.wood_load = load;
    sim.spawn_colonist(At::Face { x: 8, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    // COLONY-REACH-GATES: a fell or butcher is taken only with a store on its ground.
    place_store(sim.fauna_mut(), [2.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
    let d = jobs::fell::designate(sim.fauna_mut(), stand, site).expect("a fell designation");
    let mut felled = false;
    for t in 0..600 {
        sim.step();
        closes(&sim, t);
        if sim.flora().view().stand_at(site).is_none() {
            felled = true;
            break;
        }
    }
    assert!(felled, "the stand was felled");
    let s = state(sim.fauna());
    assert_eq!(s.designations.get(d).map(|d| d.status), Some(Status::Done), "its designation is done");
    let booked = cubarium_voxel_colony::ledger(sim.fauna()).from_flora.organic;
    let mut loads: Vec<f64> = s.items.0.iter().map(|i| i.stock.stock.qty()).collect();
    loads.sort_by(f64::total_cmp);
    eprintln!("wood: stand {wood}, booked {booked}, load {load}, loads {loads:?}");
    assert!(booked > 0.0 && booked <= wood + 1e-9, "the wood booked off the plants ({booked}) is the stand's ({wood})");
    let n = (booked / load - 1e-9).ceil() as usize;
    assert_eq!(loads.len(), n, "ceil({booked} / {load}) loads");
    assert!(loads.iter().all(|&q| q > 0.0 && q <= load + 1e-12), "each load at most {load}: {loads:?}");
    assert!(loads[1..].iter().all(|&q| (q - load).abs() <= 1e-12), "all but one full: {loads:?}");
    assert!((loads.iter().sum::<f64>() - booked).abs() < 1e-9, "the loads sum to the booked wood");
    let v = sim.world().config().voxel_m;
    let stump = [(f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v];
    for i in &s.items.0 {
        let (dx, dz) = (i.at[0] - stump[0], i.at[2] - stump[1]);
        assert!(dx.hypot(dz) <= v, "a load lies at the stump: {:?} vs {stump:?}", i.at);
    }
}

/// **A stand gone under the axe.** The colonist reaches the stand and works; the stand is taken
/// away mid-work. The fell takes nothing (no wood booked or laid) and its designation is done,
/// not left open for another colonist to walk to.
#[test]
fn a_fell_whose_stand_went_during_the_work_takes_nothing_and_closes() {
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.fell_s = 5.0;
    let mut sim = sim_with(flat_world(32, 12), FloraConfig::default(), config, 1);
    let site = Site { x: 12, y: SUPPORT_Y, z: 6 };
    let stand = match sim.edit(|e| e.place_plant(Species::Bloomcrown, At::Face { x: site.x, y: site.y, z: site.z }, PlantStage::Mature)) {
        Ok(PlantPlaced::Stand { id }) => id,
        other => panic!("a stand: {other:?}"),
    };
    let colonist = sim.spawn_colonist(At::Face { x: 8, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    // COLONY-REACH-GATES: a fell or butcher is taken only with a store on its ground.
    place_store(sim.fauna_mut(), [2.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
    let d = jobs::fell::designate(sim.fauna_mut(), stand, site).expect("a fell designation");
    let mut working = false;
    for t in 0..400 {
        sim.step();
        closes(&sim, t);
        let job = cubarium_voxel_colony::colonist(sim.fauna(), colonist).map(|c| c.1);
        if job.is_some_and(|j| j.phase == Phase::Work && j.designation == Some(d)) {
            working = true;
            break;
        }
    }
    assert!(working, "the colonist reached the stand and works it");
    sim.edit(|e| e.remove_plant(stand)).expect("the stand removed");
    for t in 0..200 {
        sim.step();
        closes(&sim, t);
    }
    let s = state(sim.fauna());
    assert_eq!(s.designations.get(d).map(|d| d.status), Some(Status::Done), "the fell is closed");
    assert_eq!(cubarium_voxel_colony::ledger(sim.fauna()).from_flora.organic, 0.0, "no wood booked");
    assert!(s.items.0.is_empty(), "no wood laid");
}

/// **A save mid-strike loads.** Saved while the colonist's strike is in its windup, the layer
/// loads through the sim's loader with the strike as it was (its bounds read from the colony
/// strike's table: the colonist lineage has no hunter of its own).
#[test]
fn a_layer_saved_mid_strike_loads_with_the_colonists_strike() {
    let mut config = FaunaConfig::default();
    short_strike(&mut config, 0.02);
    config.settlement.wood_meat.strike.windup_s = 1.0;
    config.settlement.wood_meat.strike.recovery_s = 3.0;
    plain_grazer(&mut config, 0.0, 0.0);
    let (mut sim, colonist, _g) = hunt_scene(config, 1);
    let mut seen = Vec::new();
    for _ in 0..400 {
        sim.step();
        let Some(st) = body(&sim, colonist).and_then(|c| c.strike) else { continue };
        if seen.contains(&st.phase) {
            continue;
        }
        seen.push(st.phase);
        let bytes = sim.fauna().save();
        let loaded = cubarium_voxel_sim::saved::decode_fauna(&bytes).unwrap_or_else(|e| panic!("{:?}: the save mid-strike refused: {e:#}", st.phase));
        let back = loaded.view().animals.iter().find(|a| a.id == colonist).and_then(|a| a.strike);
        assert_eq!(back, Some(st), "the strike comes back as it was");
        if seen.len() == 3 {
            break;
        }
    }
    assert!(seen.contains(&StrikePhase::Windup) && seen.contains(&StrikePhase::Recovery), "saved in the windup and the recovery: {seen:?}");
}

/// A hunt that cannot supply an assignment goal still closes on the next pass.
#[test]
fn a_hunt_whose_prey_died_unclaimed_is_closed_as_target_gone() {
    for with_colonist in [false, true] {
        let mut sim = sim_with(flat_world(32, 12), FloraConfig::default(), FaunaConfig::default(), 1);
        if with_colonist {
            sim.spawn_colonist(At::Face { x: 8, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
        }
        let grazer = place(&mut sim, Founder::Browser, 13, 6, 1.0);
        let d = jobs::hunt::designate(sim.fauna_mut(), grazer).expect("a hunt designation");
        sim.edit(|e| cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, grazer, 1.0, Founder::Chorister));
        sim.step();
        let s = state(sim.fauna());
        let hunt = s.designations.get(d).expect("the designation");
        assert_eq!(hunt.status, Status::Done);
        assert_eq!(hunt.blocked, Some(Blocked::TargetGone));
        assert!(matches!(hunt.kind, DesignationKind::Hunt { .. }));
        assert!(!s.designations.list.iter().any(|d| matches!(d.kind, DesignationKind::Butcher { .. })));
        closes(&sim, 1);
    }
}

#[test]
fn a_claimed_hunt_without_a_carcass_closes_as_target_gone() {
    let (mut sim, colonist, grazer) = hunt_scene(FaunaConfig::default(), 1);
    sim.step();
    let d = state(sim.fauna()).designations.list[0].id;
    assert_eq!(
        state(sim.fauna()).designations.get(d).unwrap().status,
        Status::Claimed(colonist)
    );
    sim.edit(|e| e.remove_animal(grazer))
        .expect("removed without a carcass");
    sim.step();
    let s = state(sim.fauna());
    let hunt = s.designations.get(d).unwrap();
    assert_eq!(hunt.status, Status::Done);
    assert_eq!(hunt.blocked, Some(Blocked::TargetGone));
    assert!(
        !s.designations
            .list
            .iter()
            .any(|d| matches!(d.kind, DesignationKind::Butcher { .. }))
    );
    closes(&sim, 2);
}

#[test]
fn a_claimed_hunt_hands_off_a_nearby_veilhound_kill() {
    let (mut sim, colonist, grazer) = hunt_scene(FaunaConfig::default(), 1);
    sim.step();
    let d = state(sim.fauna()).designations.list[0].id;
    assert_eq!(
        state(sim.fauna()).designations.get(d).unwrap().status,
        Status::Claimed(colonist)
    );
    sim.edit(|e| {
        cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, grazer, 1.0, Founder::Chorister)
    });
    assert!(body(&sim, grazer).is_none());
    assert!(sim.fauna().view().remains.iter().any(|r| r.id == grazer && r.held.organic > 0.0), "its dead body lies there");
    for _ in 0..3 {
        sim.step();
    }
    let s = state(sim.fauna());
    let hunt = s.designations.get(d).unwrap();
    assert_eq!(hunt.status, Status::Done);
    assert_eq!(hunt.blocked, None);
    assert!(
        s.designations
            .list
            .iter()
            .any(|d| matches!(d.kind, DesignationKind::Butcher { remains, .. } if remains == grazer) && d.status != Status::Done)
    );
    closes(&sim, 4);
}

#[test]
fn a_butcher_with_a_missing_or_spent_pool_closes_as_target_gone() {
    for spent in [false, true] {
        let mut sim = sim_with(
            flat_world(32, 12),
            FloraConfig::default(),
            FaunaConfig::default(),
            1,
        );
        // REMAINS: a butcher names a dead body; missing, one that never lay there.
        let site = Site { x: 13, y: SUPPORT_Y, z: 6 };
        let remains = if spent {
            let grazer = place(&mut sim, Founder::Browser, 13, 6, 1.0);
            sim.edit(|e| {
                cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, grazer, 1.0, Founder::Chorister)
            });
            grazer
        } else {
            u64::MAX >> 1
        };
        // COLONY-REACH-GATES: a butcher is taken only with a store on its ground.
        place_store(sim.fauna_mut(), [2.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
        let d = cubarium_voxel_colony::offer(sim.fauna_mut(), DesignationKind::Butcher { remains, site }, None, true).unwrap();
        if spent {
            let colonist = sim
                .spawn_colonist(
                    At::Face {
                        x: 8,
                        y: SUPPORT_Y,
                        z: 6,
                    },
                    0.0,
                )
                .unwrap();
            sim.step();
            assert_eq!(
                state(sim.fauna()).designations.get(d).unwrap().status,
                Status::Claimed(colonist)
            );
            // Spent by another hand: the whole body taken off its record.
            sim.edit(|e| {
                let taken = cubarium_voxel_fauna::ecs::colony_lane(e.fauna.ecs_mut(), |l| l.take_remains(remains, f64::MAX));
                assert!(taken.organic > 0.0, "the body");
            });
        }
        sim.step();
        let s = state(sim.fauna());
        let butcher = s.designations.get(d).unwrap();
        assert_eq!(butcher.status, Status::Done);
        assert_eq!(butcher.blocked, Some(Blocked::TargetGone));
    }
}

/// Sets the colony's carried load (`carry_load`, a share of the carrier's body) so that
/// `colonist`'s load is `load` organic units (FOOD-STAPLE-2: a butcher's cut is that load).
fn set_meat_load(sim: &mut Sim, colonist: u64, load: f64) {
    let body = sim.fauna().view().animals.iter().find(|a| a.id == colonist).expect("the colonist").body;
    sim.fauna_mut().config_mut().settlement.gather.carry_body_fraction = load / body;
}
