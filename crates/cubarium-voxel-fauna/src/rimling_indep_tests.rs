//! RS-RIMLING-TESTS: the independent pass over the rimling's eggs, young, pods and eaters
//! (requirement `/build/scratch/RS-RIMLING/brief.md` "Deliver" 1-6; plan
//! `/build/scratch/RIMLING-PLAN/plan.md` §2). Every expectation is a rule the requirement
//! states or hand arithmetic on a small fixture built here; tuned numbers are only read from the
//! config to build relations (a threshold's meaning), never pinned. The implementer's
//! `rimling_tests.rs` is not copied: these cases sit beside it at its gaps (a shower through the
//! real weather read, rain as the eggs come of age, eggs outliving their host, per-take leaf
//! accounting, the lift threshold both sides, equal total leaf dense against mixed, flight
//! against rock and both seams, joins on landing, the eaters' reach, the bellwing, whole-cycle
//! conservation from the stocks themselves).
//!
//! Fixtures: a 32 x 32 soil plain at 0.25 m, soil at `y = 1..=2`, so a plain column's support
//! face is `y = 2` (surface 0.75 m); wet soil sits at field capacity.

use crate::larva::{Cohort, Larva, LarvaHost};
use crate::pods::{self, AgeBin, PodState, RimlingConfig, RimlingFounding, RimlingPod, Trip};
use crate::rimling_eggs::EggCohort;
use crate::{Command, Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, Face, FaceDir, FaceLayer, Flora, FloraConfig, Site, Species as Plant, Taken, VineSeed,
};

const V: f64 = 0.25;
const RL: Founder = Founder::Rimling;
const SURFACE: f64 = 0.75;

// ------------------------------------------------------------------ fixtures

fn soil_world(wet: bool, height: u32, topology: Topology) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 32,
        height,
        depth: 32,
        voxel_m: V,
        topology,
        seed: 5,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..32u32 {
        for x in 0..32i64 {
            for y in 1..=2u32 {
                if wet {
                    w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                }
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn flat(wet: bool) -> World {
    soil_world(wet, 16, Topology::Ring)
}

fn moisture(w: &World, x: i64, z: u32) -> f64 {
    crate::body::ground_moisture(&w.view(), x, 2, z)
}

fn flora_config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.vaulttree.fruit_per_s = 0.0;
    c.vaulttree.fruit_cap = 0.0;
    c
}

/// A full-grown stand of `species` on `(x, z)`: its site and id.
fn plant(flora: &mut Flora, w: &World, x: i64, z: u32, species: Plant) -> (Site, u64) {
    let wood = flora.config().species(species).wood_max;
    assert!(flora.apply(w, FloraCommand::Seed { x, z, species, wood }), "fixture: a {species:?} at ({x}, {z})");
    let fv = flora.view();
    let s = fv
        .stands
        .iter()
        .find(|s| i64::from(s.site.x) == x && s.site.z == z && s.species == species)
        .expect("fixture: the stand just seeded");
    (s.site, s.id)
}

/// The default config with the rimling's knobs and larva table edited.
fn config(f: impl Fn(&mut RimlingConfig, &mut Larva)) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let mut t = c.founder(RL).larva.expect("the rimling has a larva table");
    f(&mut c.rimling, &mut t);
    c.founders[RL.index()].larva = Some(t);
    c
}

fn ticks(s: f64) -> u64 {
    cubarium_voxel::ticks_at_least_one(s.max(cubarium_voxel::DT))
}

/// The tick moved to the next multiple of `every` seconds (phase 0).
fn turn(fauna: &mut Fauna, every: f64) {
    let s = ticks(every);
    fauna.tick = (fauna.tick / s + 1) * s;
}

fn egg_step(fauna: &mut Fauna, w: &World, flora: &mut Flora) {
    turn(fauna, fauna.config().rimling.egg_step_s);
    fauna.lane(|cx| crate::rimling_eggs::step(cx, &w.view(), flora));
}

fn field_step(fauna: &mut Fauna, w: &World, flora: &mut Flora) {
    let t = fauna.config().founder(RL).larva.expect("the table");
    turn(fauna, t.step_s);
    let mut born = Vec::new();
    fauna.lane(|cx| crate::larva::step_field(cx, &w.view(), flora, &mut born));
    assert!(born.is_empty(), "the rimling never makes bodies");
}

fn ecology(fauna: &mut Fauna, w: &World, flora: &mut Flora) {
    turn(fauna, fauna.config().rimling.pod_step_s);
    fauna.lane(|cx| pods::step_ecology(cx, &w.view(), flora));
}

fn motion(fauna: &mut Fauna, w: &World, flora: &mut Flora) {
    turn(fauna, fauna.config().rimling.pod_move_s);
    fauna.lane(|cx| pods::step_motion(cx, &w.view(), flora));
}

/// A rain episode begins now (the fauna's weather read sees rain).
fn rain_on(fauna: &mut Fauna) {
    fauna.lane(|cx| cx.eggs.note_rain(true));
}

/// `count` mature-or-not eggs of `age_s` on soil face `site`, paid as introduced matter.
fn place_eggs(fauna: &mut Fauna, site: Site, count: u32, age_s: f64) -> f64 {
    let sc = fauna.config().founder(RL).core;
    let o = f64::from(count) * sc.reproduction.egg_organic;
    let most = fauna.config().rimling.egg_cohorts_max;
    fauna.lane(|cx| {
        let e = EggCohort {
            count,
            organic: o,
            mineral: sc.n_tissue * o,
            energy: sc.energy_density * o,
            age_s,
            viability: 1.0,
            rain_mark: cx.eggs.rain_episodes,
            dose: 0.0,
        };
        let t = Taken { organic: e.organic, mineral: e.mineral, energy: e.energy };
        let l = cx.ledger_mut();
        l.introduced_organic_in += t.organic;
        l.introduced_mineral_in += t.mineral;
        l.introduced_energy_in += t.energy;
        l.rimling.eggs_founded.add(f64::from(count), t);
        crate::rimling_eggs::lay(&mut cx.eggs, site, e, most);
    });
    o
}

/// `count` hatched young of `body` each, `age` past hatching.
fn young(fauna: &Fauna, count: f64, body: f64, age: f64) -> Cohort {
    let sc = fauna.config().founder(RL).core;
    let organic = count * body;
    Cohort {
        count,
        organic,
        mineral: sc.n_tissue * organic,
        energy: sc.energy_density * organic,
        age_s: sc.reproduction.incubation_s + age,
        unfed_s: 0.0,
        mother: None,
        dose: 0.0,
    }
}

/// A young body halfway (by mass) between the egg and emergence.
fn mid_body(fauna: &Fauna) -> f64 {
    let (_, target) = crate::larva::emerge_size(fauna, RL).expect("a larva lineage");
    let egg = fauna.config().founder(RL).core.reproduction.egg_organic;
    0.5 * (egg + target)
}

fn on(fauna: &Fauna, host: LarvaHost) -> f64 {
    fauna.view().larvae.host(host).map_or(0.0, |h| h.count())
}

fn eggs_now(fauna: &Fauna) -> u64 {
    fauna.view().eggs.eggs()
}

fn litter_at(flora: &Flora, site: Site) -> f64 {
    flora.view().ground_at(site).map_or(0.0, |g| g.litter)
}

fn carrion_all(flora: &Flora) -> f64 {
    flora.view().ground.iter().map(|g| g.carrion).sum()
}

fn litter_all(flora: &Flora) -> f64 {
    flora.view().ground.iter().map(|g| g.litter).sum()
}

fn edible(flora: &Flora, site: Site) -> f64 {
    let fv = flora.view();
    fv.stand_in(site, FaceLayer::Plant).map_or(0.0, |s| fv.edible_foliage(s))
}

/// Insects thin a stand's edible leaf to at most `keep`.
fn thin_to(flora: &mut Flora, site: Site, keep: f64) {
    for _ in 0..200 {
        let e = edible(flora, site);
        if e <= keep || flora.take_foliage_by_insects_in(site, FaceLayer::Plant, e - keep).is_none() {
            break;
        }
    }
    assert!(edible(flora, site) <= keep * (1.0 + 1e-9) + 1e-15, "fixture: thinned to {keep}");
}

fn rel(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * a.abs().max(b.abs()).max(1e-300)
}

/// A pod of `heads` at `pos` in `state`, its stores at the tissue stoichiometry, one age bin.
fn pod(fauna: &Fauna, heads: u32, pos: [f64; 3], state: PodState, site: Option<Site>) -> RimlingPod {
    let sc = fauna.config().founder(RL).core;
    let body = f64::from(heads) * sc.body_max;
    let reserve = body / 4.0;
    RimlingPod {
        id: 0,
        pos,
        prev_pos: pos,
        state,
        count: heads,
        body,
        reserve,
        mineral: sc.n_tissue * (body + reserve),
        energy: sc.energy_density * (body + reserve),
        ages: vec![AgeBin { count: heads, born_s: 0.0 }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: 0.0,
        trip: Trip { to: pos, stay_s: 0.0, site, anchor: None },
    }
}

/// A pod settled on stand `id` at `site`, at the host's landing point.
fn settled_on(fauna: &Fauna, w: &World, flora: &Flora, id: u64, site: Site, heads: u32) -> RimlingPod {
    let at = pods::host_point(&w.view(), &flora.view(), &fauna.config().rimling, LarvaHost::Stand(id), site, None);
    pod(fauna, heads, at, PodState::Settled { host: LarvaHost::Stand(id) }, Some(site))
}

/// `p` into the layer, booked introduced so the books stay closed; its id.
fn add(fauna: &mut Fauna, p: RimlingPod) -> u64 {
    fauna
        .lane(|cx| {
            let t = Taken { organic: p.body + p.reserve, mineral: p.mineral, energy: p.energy };
            let l = cx.ledger_mut();
            l.introduced_organic_in += t.organic;
            l.introduced_mineral_in += t.mineral;
            l.introduced_energy_in += t.energy;
            l.rimling.adults_founded.add(f64::from(p.count), t);
            cx.pods.add(p)
        })
        .expect("a pod with heads")
}

fn all_pods(fauna: &Fauna) -> Vec<RimlingPod> {
    fauna.view().pods.pods().to_vec()
}

/// Whether point `q` (metres) lies inside a solid voxel (below the floor counts solid).
fn in_rock(w: &World, q: [f64; 3]) -> bool {
    let c = w.config();
    let y = (q[1] / V).floor();
    if y < 0.0 {
        return true;
    }
    if y >= f64::from(c.height) {
        return false;
    }
    let x = ((q[0] / V).floor() as i64).rem_euclid(i64::from(c.width));
    let z = ((q[2] / V).floor() as i64).rem_euclid(i64::from(c.depth)) as u32;
    w.view().is_solid(x, y as u32, z)
}

/// The shortest signed offset from `a` to `b` on a ring of length `len`.
fn wrapped(a: f64, b: f64, len: f64) -> f64 {
    let d = (b - a).rem_euclid(len);
    if d > 0.5 * len { d - len } else { d }
}

// ------------------------------------------------------------------ eggs

/// **Dry soil's eggs wait; a shower between two egg steps is not missed.** Mature eggs under a
/// leafy tree, stepped through the layer's real tick (its weather read sees a dry world every
/// tick): an egg step with no rain hatches nothing; then one tick of rain begins and ends
/// before the next egg step. On wet soil every egg (viability held at 1) hatches onto the
/// tree at that step; on dry soil none does.
#[test]
fn dry_soil_eggs_wait_and_a_shower_between_two_egg_steps_hatches_damp_soil_eggs() {
    let wet = flat(true);
    let dry = flat(false);
    let moist = moisture(&wet, 10, 10);
    assert!(moist > 0.0, "fixture: wet soil holds water");
    assert!(moisture(&dry, 10, 10) < 0.5 * moist, "fixture: dry soil is drier than the hatch line");
    let run = |w: &World| -> (u64, f64) {
        let mut flora = Flora::new(flora_config());
        let (site, id) = plant(&mut flora, w, 10, 10, Plant::Vaulttree);
        let mut fauna = Fauna::new(config(|r, t| {
            r.egg_hatch_moisture = 0.5 * moist;
            r.egg_viability_per_s = 0.0;
            t.death_per_s = 0.0;
        }));
        let mature = fauna.config().rimling.egg_mature_s;
        place_eggs(&mut fauna, site, 40, mature);
        let every = ticks(fauna.config().rimling.egg_step_s);
        let age = |f: &Fauna| f.view().eggs.at(site).iter().map(|c| c.age_s).fold(0.0, f64::max);
        // Up to the first egg step: no rain has begun.
        let a0 = age(&fauna);
        for _ in 0..=every {
            fauna.step_with(w, &mut flora, 1);
            if age(&fauna) > a0 {
                break;
            }
        }
        assert!(age(&fauna) > a0, "fixture: an egg step ran");
        assert_eq!((eggs_now(&fauna), on(&fauna, LarvaHost::Stand(id))), (40, 0.0), "no rain yet: they wait");
        // One tick of rain, over before the next egg step.
        rain_on(&mut fauna);
        fauna.step_with(w, &mut flora, 1);
        assert!(!fauna.view().eggs.raining, "fixture: the shower is over (the world is dry)");
        let a1 = age(&fauna);
        for _ in 0..=every {
            fauna.step_with(w, &mut flora, 1);
            if eggs_now(&fauna) == 0 || age(&fauna) > a1 {
                break;
            }
        }
        (eggs_now(&fauna), on(&fauna, LarvaHost::Stand(id)))
    };
    assert_eq!(run(&wet), (0, 40.0), "wet soil: every egg hatches onto the tree after the shower");
    assert_eq!(run(&dry), (40, 0.0), "dry soil: the eggs wait");
}

/// **A rain falling as the eggs come of age hatches them.** Eggs half an egg step short of
/// maturity; a rain begins before the step that matures them and keeps falling: within that
/// step and the next they hatch. The same eggs with no rain do not.
#[test]
fn a_rain_falling_as_the_eggs_come_of_age_hatches_them() {
    let w = flat(true);
    let moist = moisture(&w, 10, 10);
    let run = |rain: bool| -> f64 {
        let mut flora = Flora::new(flora_config());
        let (site, id) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
        let mut fauna = Fauna::new(config(|r, t| {
            r.egg_hatch_moisture = 0.5 * moist;
            r.egg_viability_per_s = 0.0;
            t.death_per_s = 0.0;
        }));
        let r = fauna.config().rimling;
        place_eggs(&mut fauna, site, 30, r.egg_mature_s - 0.5 * r.egg_step_s);
        if rain {
            rain_on(&mut fauna);
        }
        for _ in 0..2 {
            if rain {
                rain_on(&mut fauna); // still raining: no new episode
            }
            egg_step(&mut fauna, &w, &mut flora);
        }
        assert!(!rain || fauna.view().eggs.rain_episodes == 1, "fixture: one rain episode");
        on(&fauna, LarvaHost::Stand(id))
    };
    assert_eq!(run(true), 30.0, "a rain falling while they are of age hatches every egg");
    assert_eq!(run(false), 0.0, "no rain: they wait");
}

/// **Eggs outlive their host; with no host in reach they wait, then die to litter.** Mature
/// eggs under a tree that is then cleared; a shower on moist soil hatches none (no leafy host
/// within reach) and they wait. Their viability is set to fall under the minimum between the
/// second and third steps (`exp(-r 2 dt) > min > exp(-r 3 dt)` with `r = -ln(min) / 2.5 dt`):
/// they hold through two steps and the third kills all of them, every unit of their matter to
/// the litter of their own face and none to carrion.
#[test]
fn eggs_outlive_their_host_wait_with_no_host_in_reach_then_die_to_litter() {
    let w = flat(true);
    let moist = moisture(&w, 10, 10);
    let mut flora = Flora::new(flora_config());
    let (site, _) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
    let dt = ticks(RimlingConfig::default().egg_step_s) as f64 * cubarium_voxel::DT;
    let min = 0.1;
    let mut fauna = Fauna::new(config(|r, _| {
        r.egg_hatch_moisture = 0.5 * moist;
        r.egg_viable_min = min;
        r.egg_viability_per_s = -min.ln() / (2.5 * dt);
    }));
    assert_eq!(ticks(fauna.config().rimling.egg_step_s) as f64 * cubarium_voxel::DT, dt);
    let mature = fauna.config().rimling.egg_mature_s;
    let organic = place_eggs(&mut fauna, site, 40, mature);
    assert!(flora.apply(&w, FloraCommand::Clear { x: 10, z: 10 }), "fixture: the host is cleared");
    assert!(flora.view().stands_on(site).is_empty(), "fixture: no plant left on the face");
    rain_on(&mut fauna);
    let litter0 = litter_at(&flora, site);
    let carrion0 = carrion_all(&flora);
    for k in 1..=2 {
        egg_step(&mut fauna, &w, &mut flora);
        assert_eq!(eggs_now(&fauna), 40, "step {k}: no host in reach, still viable: they wait");
    }
    assert!(fauna.view().larvae.is_empty(), "no young anywhere");
    egg_step(&mut fauna, &w, &mut flora);
    assert_eq!(eggs_now(&fauna), 0, "under the viability minimum they die");
    let b = fauna.view().ledger.rimling;
    let died: f64 = b.eggs_died.iter().map(|f| f.heads).sum();
    assert_eq!(died, 40.0, "every egg booked dead");
    assert!(rel(litter_at(&flora, site) - litter0, organic, 1e-9), "all of their matter to their face's litter");
    assert_eq!(carrion_all(&flora), carrion0, "none to carrion");
}

/// **A tree replaced on the same face does not inherit young, and the eggs below hatch onto
/// the new one.** Young and mature eggs at a tree; the tree is cleared and a new one seeded on
/// the same face. The young die with their host (to litter, booked host deaths) and none sit
/// on the new stand; the eggs survive, and the next rain hatches them onto the new stand.
#[test]
fn a_replaced_tree_does_not_inherit_young_but_the_eggs_below_hatch_onto_it() {
    let w = flat(true);
    let moist = moisture(&w, 10, 10);
    let mut flora = Flora::new(flora_config());
    let (site, old) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
    let mut fauna = Fauna::new(config(|r, t| {
        r.egg_hatch_moisture = 0.5 * moist;
        r.egg_viability_per_s = 0.0;
        t.death_per_s = 0.0;
    }));
    let body = mid_body(&fauna);
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Stand(old), site, None, young(&fauna, 25.0, body, 60.0));
    let mature = fauna.config().rimling.egg_mature_s;
    place_eggs(&mut fauna, site, 20, mature);
    assert!(flora.apply(&w, FloraCommand::Clear { x: 10, z: 10 }));
    let (site2, new) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
    assert_eq!(site2, site, "fixture: the same face");
    assert_ne!(new, old, "fixture: a new stand");
    let litter0 = litter_at(&flora, site);
    field_step(&mut fauna, &w, &mut flora);
    assert_eq!(on(&fauna, LarvaHost::Stand(new)), 0.0, "the new tree inherits no young");
    assert_eq!(on(&fauna, LarvaHost::Stand(old)), 0.0, "the old tree's young are gone");
    assert_eq!(fauna.view().ledger.larva.died_host, 25.0, "they died with their host");
    assert!(litter_at(&flora, site) > litter0, "to the face's litter");
    assert_eq!(eggs_now(&fauna), 20, "the eggs outlive the old tree");
    rain_on(&mut fauna);
    egg_step(&mut fauna, &w, &mut flora);
    assert_eq!(on(&fauna, LarvaHost::Stand(new)), 20.0, "the rain hatches them onto the new tree");
}

/// **The glowcap is never a host.** Mature eggs on moist soil under a glowcap (a fungus whose
/// caps are edible tissue) and no plant: a shower hatches nothing. A pod lifting off a
/// stripped tree beside the glowcap, with no other plant near, drifts with no goal.
#[test]
fn the_glowcap_is_never_a_host() {
    let w = flat(true);
    let moist = moisture(&w, 10, 10);
    let mut flora = Flora::new(flora_config());
    let (gsite, _) = plant(&mut flora, &w, 10, 10, Plant::Glowcap);
    {
        let fv = flora.view();
        let g = fv.stands_on(gsite).iter().find(|s| s.species == Plant::Glowcap).expect("the glowcap");
        assert!(fv.edible_foliage(g) > 0.0, "fixture: the glowcap holds edible cap tissue");
    }
    let mut fauna = Fauna::new(config(|r, _| {
        r.egg_hatch_moisture = 0.5 * moist;
        r.egg_viability_per_s = 0.0;
        r.death_per_s = 0.0;
        r.lay_every_s = 1e9;
        r.hop_s = 1e9;
    }));
    let mature = fauna.config().rimling.egg_mature_s;
    place_eggs(&mut fauna, gsite, 30, mature);
    rain_on(&mut fauna);
    egg_step(&mut fauna, &w, &mut flora);
    assert_eq!(eggs_now(&fauna), 30, "no egg hatches onto a glowcap");
    assert!(fauna.view().larvae.is_empty(), "no young anywhere");

    let (tsite, tid) = plant(&mut flora, &w, 12, 10, Plant::Vaulttree);
    let p = settled_on(&fauna, &w, &flora, tid, tsite, 30);
    add(&mut fauna, p);
    thin_to(&mut flora, tsite, 0.0);
    ecology(&mut fauna, &w, &mut flora);
    let ps = all_pods(&fauna);
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0].state, PodState::Flying { goal: None }, "a glowcap is no landing host: it drifts");
}

// ------------------------------------------------------------------ young

/// One field step of young on `host` and the stores it moves: the host plant's own organic
/// matter (read by `living`), the young's, the layer's respired matter and all litter.
fn feed_once(
    fauna: &mut Fauna,
    w: &World,
    flora: &mut Flora,
    living: &dyn Fn(&Flora) -> f64,
) -> (f64, f64, f64, f64) {
    let read = |fauna: &Fauna, flora: &Flora| {
        let v = fauna.view();
        (living(flora), v.larvae.organic(), v.ledger.respired_out, litter_all(flora))
    };
    let (p0, y0, r0, l0) = read(fauna, flora);
    field_step(fauna, w, flora);
    let (p1, y1, r1, l1) = read(fauna, flora);
    (p0 - p1, y1 - y0, r1 - r0, l1 - l0)
}

/// The leaf a take moved: the plant lost leaf, the young gained tissue (at most the table's
/// yield of what was taken; growth is asked only of leaf that carries mineral), and the loss
/// is the gain plus the waste (respired and to litter).
fn check_take(name: &str, (leaf, gain, respired, litter): (f64, f64, f64, f64), y: f64, grows: bool) {
    assert!(leaf > 0.0, "{name}: the host loses leaf ({leaf})");
    assert!(!grows || gain > 0.0, "{name}: the young gain tissue ({gain})");
    assert!(gain <= y * leaf * (1.0 + 1e-9), "{name}: tissue built is at most the yield of the leaf ({gain} of {leaf})");
    assert!(
        rel(leaf, gain + respired + litter, 1e-9),
        "{name}: the leaf taken ({leaf}) is the gain ({gain}) plus respired ({respired}) plus litter ({litter})"
    );
}

/// **Young feed on a stand (any leafy species), a vine face within reach, and a field patch;
/// each take lowers that plant's leaf by what the young gained plus waste.** Three separate
/// one-host fixtures (so the respired and litter flows belong to that host); larval deaths
/// off. On the vine, every face out of the young's reach of their anchor keeps its leaf; on the
/// field, the cells of the next patch keep theirs.
#[test]
fn young_feed_on_a_stand_a_vine_face_and_a_field_patch_and_the_leaf_is_gain_plus_waste() {
    let w = {
        let mut w = flat(true);
        for y in 1..=12 {
            w.apply(WorldCommand::SetMaterial { x: 6, y, z: 2, material: Material::Rock });
        }
        w
    };
    let cfg = config(|_, t| t.death_per_s = 0.0);
    let t = cfg.founder(RL).larva.unwrap();
    let y = t.foliage_yield;

    // A stand that is not a vaulttree: any leafy plant hosts the rimling.
    let mut flora = Flora::new(flora_config());
    let (site, id) = plant(&mut flora, &w, 14, 14, Plant::Bloomcrown);
    let mut fauna = Fauna::new(cfg.clone());
    let body = mid_body(&fauna);
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Stand(id), site, None, young(&fauna, 40.0, body, 60.0));
    let stand = move |f: &Flora| f.view().stands_on(site).iter().find(|s| s.id == id).map_or(0.0, |s| s.material());
    check_take("stand", feed_once(&mut fauna, &w, &mut flora, &stand), y, true);

    // A vine on the rock's -x faces, rows 3..=10; the young anchored at row 3.
    let mut flora = Flora::new(flora_config());
    let first = Face::new(6, 3, 2, FaceDir::NegX);
    let vid = flora
        .seed_vine(&w, VineSeed { root: Site { x: 5, y: 2, z: 2 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine");
    let mut faces = vec![first];
    for row in 4..=10 {
        let f = Face::new(6, row, 2, FaceDir::NegX);
        assert!(flora.cover_face(&w, vid, f, 1.0), "fixture: cover row {row}");
        faces.push(f);
    }
    let leaf_mass = flora.config().latticevine.leaf_mass;
    let leaves = |f: &Flora| -> Vec<f64> { faces.iter().map(|&x| f.view().cover.face(x).map_or(0.0, |c| c.leafiness)).collect() };
    let vine_leaf = |f: &Flora| -> f64 { f.view().cover.faces_of(vid).iter().map(|c| c.leafiness * leaf_mass).sum() };
    let mut fauna = Fauna::new(cfg.clone());
    let root = flora.view().cover.vine(vid).expect("the vine").root;
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Vine(vid), root, Some(first), young(&fauna, 40.0, body, 60.0));
    let before = leaves(&flora);
    // A vine seeded by hand holds no mineral (`Flora::seed_vine`), so its leaf builds no tissue:
    // here only the leaf's own accounting is asked of it.
    let vine_mineral = flora.view().cover.vine(vid).expect("the vine").mineral;
    check_take("vine", feed_once(&mut fauna, &w, &mut flora, &vine_leaf), y, vine_mineral > 0.0);
    let after = leaves(&flora);
    let reach = t.vine_reach_m;
    let mut near_fed = false;
    for (k, row) in (3..=10u32).enumerate() {
        let d = f64::from(row - 3) * V;
        if d > reach + 1e-9 {
            assert_eq!(after[k], before[k], "row {row}, {d} m from the anchor (reach {reach} m), keeps its leaf");
        } else if after[k] < before[k] {
            near_fed = true;
        }
    }
    assert!(near_fed, "a face within reach is eaten");
    assert!(reach < 7.0 * V, "fixture: some faces lie out of reach");

    // A field patch of springturf; the patch to its -x is the control.
    let mut fc = flora_config();
    fc.groundcover_field = true;
    let mut flora = Flora::new(fc);
    let wood = flora.config().species(Plant::Springturf).wood_max;
    for z in 16..24 {
        for x in 8..24 {
            flora.apply(&w, FloraCommand::Seed { x, z, species: Plant::Springturf, wood });
        }
    }
    let n = crate::larva::patch_cells(&t, V);
    assert_eq!(f64::from(n) * V, t.field_patch_m, "fixture: a patch is a whole number of voxels");
    assert!(n <= 8, "fixture: the patches split at x = 16");
    let foliage = |f: &Flora, x: u32, z: u32| -> f64 {
        f.view()
            .field
            .cell_at(Site { x, y: 2, z })
            .and_then(|c| c.stocks.iter().find(|s| s.species == Plant::Springturf).map(|s| s.foliage))
            .unwrap_or(0.0)
    };
    let cell = Site { x: 20, y: 2, z: 20 };
    assert!(foliage(&flora, 20, 20) > 0.0 && foliage(&flora, 10, 20) > 0.0, "fixture: springturf cells with leaf");
    let anchor = crate::larva::patch_anchor(cell, n);
    assert!(anchor.x > 10, "fixture: the control cell is in another patch");
    let patch = LarvaHost::Field { anchor, species: Plant::Springturf };
    let mut fauna = Fauna::new(cfg);
    fauna.introduce_larvae_on(&flora, RL, patch, cell, None, young(&fauna, 40.0, body, 60.0));
    let control0 = foliage(&flora, 10, 20);
    let field = |f: &Flora| f.view().field.stocks(f.config()).0;
    check_take("field patch", feed_once(&mut fauna, &w, &mut flora, &field), y, true);
    assert_eq!(foliage(&flora, 10, 20), control0, "a cell of another patch keeps its leaf");
}

/// **Emergence moves whole heads into a pod; the fraction stays.** 25.5 young ready to emerge
/// on a tree: one field step makes a pod of exactly 25 heads settled on that tree, carrying
/// 25/25.5 of their matter, and half a young stays. With a pod already settled there, the
/// emerging heads join it.
#[test]
fn emergence_moves_whole_heads_into_a_pod_at_the_host_and_the_fraction_stays() {
    let w = flat(true);
    let run = |resident: u32| -> (Fauna, u64, f64) {
        let mut flora = Flora::new(flora_config());
        let (site, id) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
        let mut fauna = Fauna::new(config(|r, t| {
            t.death_per_s = 0.0;
            r.death_per_s = 0.0;
        }));
        let (_, target) = crate::larva::emerge_size(&fauna, RL).expect("a larva lineage");
        let period = fauna.config().founder(RL).larva.unwrap().period_s;
        fauna.introduce_larvae_on(&flora, RL, LarvaHost::Stand(id), site, None, young(&fauna, 25.5, target, period));
        if resident > 0 {
            let p = settled_on(&fauna, &w, &flora, id, site, resident);
            add(&mut fauna, p);
        }
        let y0 = fauna.view().larvae.organic();
        field_step(&mut fauna, &w, &mut flora);
        (fauna, id, y0)
    };
    let (fauna, id, y0) = run(0);
    let ps = all_pods(&fauna);
    assert_eq!(ps.len(), 1, "one pod");
    assert_eq!(ps[0].count, 25, "whole heads only");
    assert_eq!(ps[0].state, PodState::Settled { host: LarvaHost::Stand(id) }, "settled on its host");
    // A 10-s step of upkeep is far under a thousandth of the tissue.
    assert!(rel(ps[0].organic(), y0 * 25.0 / 25.5, 1e-3), "its matter: {} against {}", ps[0].organic(), y0 * 25.0 / 25.5);
    assert!(rel(on(&fauna, LarvaHost::Stand(id)), 0.5, 1e-9), "half a young stays at the host");
    assert_eq!(fauna.view().ledger.rimling.adults_emerged.heads, 25.0);

    let (fauna, id, _) = run(12);
    let ps = all_pods(&fauna);
    assert_eq!(ps.len(), 1, "the emerging heads join the pod settled there");
    assert_eq!((ps[0].count, ps[0].state), (37, PodState::Settled { host: LarvaHost::Stand(id) }));
}

// ------------------------------------------------------------------ pods

/// **Lift on shortage, both sides of the line, and on the hop timer.** A pod's host is short
/// when its edible leaf is under `eat_per_head_s · heads · lift_leaf_s` (the plan: "about half a
/// day of the pod's need"). With leaf for 1.5 times that, the pod stays; for 0.5 times, it
/// lifts. On a full tree with the hop timer at one pod step, it lifts all the same.
#[test]
fn a_pod_lifts_when_its_host_is_short_and_on_its_hop_timer_but_not_before() {
    let w = flat(true);
    let run = |keep_of_need: Option<f64>, hop_s: f64| -> (PodState, u64) {
        let mut flora = Flora::new(flora_config());
        let (site, id) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
        let mut fauna = Fauna::new(config(|r, _| {
            r.death_per_s = 0.0;
            r.lay_every_s = 1e9;
            r.hop_s = hop_s;
        }));
        let r = fauna.config().rimling;
        let heads = 50;
        let need = r.eat_per_head_s * f64::from(heads) * r.lift_leaf_s;
        if let Some(k) = keep_of_need {
            assert!(edible(&flora, site) > 1.5 * need, "fixture: the full tree holds more than the test needs");
            thin_to(&mut flora, site, k * need);
        }
        let p = settled_on(&fauna, &w, &flora, id, site, heads);
        add(&mut fauna, p);
        ecology(&mut fauna, &w, &mut flora);
        let ps = all_pods(&fauna);
        assert_eq!(ps.len(), 1);
        (ps[0].state, fauna.view().ledger.rimling.lifts)
    };
    let (s, lifts) = run(Some(1.5), 1e9);
    assert!(matches!(s, PodState::Settled { .. }) && lifts == 0, "leaf for 1.5 times the need: it stays ({s:?})");
    let (s, lifts) = run(Some(0.5), 1e9);
    assert!(matches!(s, PodState::Flying { .. }) && lifts == 1, "leaf for half the need: it lifts ({s:?})");
    let step = RimlingConfig::default().pod_step_s;
    let (s, lifts) = run(None, step);
    assert!(matches!(s, PodState::Flying { .. }) && lifts == 1, "a full tree, the hop timer run out: it lifts ({s:?})");
}

/// **With equal total leaf, a dense row takes the lifted pod whole; sparse mixed hosts split
/// it.** A pod of `N` heads lifts off a stripped tree. Dense: the tree beside it (within a row
/// hop) holds leaf for `3H + 1.5` heads' stay, more than `N`: the whole pod flies there and
/// lands there whole. Sparse: three hosts of three different species around it hold
/// `H + 0.5` heads' stay each (the same total): no one host holds the pod, so it splits among
/// them, at most `split_ways` parts, no part under `split_min_heads`, none more than its host's
/// spare `H`, every head placed, each part to a different host.
#[test]
fn with_equal_total_leaf_a_dense_row_takes_the_pod_whole_and_sparse_mixed_hosts_split_it() {
    let w = flat(true);
    let knobs = |r: &mut RimlingConfig, _: &mut Larva| {
        r.death_per_s = 0.0;
        r.lay_every_s = 1e9;
        r.hop_s = 1e9;
        r.split_ways = 3;
        r.split_min_heads = 3;
    };
    let r = config(knobs).rimling;
    let per = r.eat_per_head_s * r.lift_leaf_s;
    assert!(per > 0.0);
    let mixed = [(12, 10, Plant::Bloomcrown), (10, 12, Plant::Lanternberry), (8, 10, Plant::Umbrellafrond)];
    // H from the smallest full mixed stand, so each can hold it.
    let h = {
        let mut flora = Flora::new(flora_config());
        let sites: Vec<Site> = mixed.iter().map(|&(x, z, s)| plant(&mut flora, &w, x, z, s).0).collect();
        let least = sites.iter().map(|&s| edible(&flora, s)).fold(f64::INFINITY, f64::min);
        ((least / per).floor() - 1.0).min(40.0)
    };
    assert!(h >= 9.0, "fixture: a mixed host holds at least 9 heads' stay ({h})");
    let n = (2.5 * h).floor() as u32;
    assert!(f64::from(n) > h && f64::from(n) <= 3.0 * h, "fixture: no sparse host holds the pod, all three do");

    // Dense.
    let mut flora = Flora::new(flora_config());
    let (a, ida) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
    let (b, idb) = plant(&mut flora, &w, 12, 10, Plant::Vaulttree);
    assert!(edible(&flora, b) >= (3.0 * h + 1.5) * per, "fixture: the row's tree can hold the pod");
    thin_to(&mut flora, b, (3.0 * h + 1.5) * per);
    let mut fauna = Fauna::new(config(knobs));
    let p = settled_on(&fauna, &w, &flora, ida, a, n);
    add(&mut fauna, p);
    thin_to(&mut flora, a, 0.0);
    ecology(&mut fauna, &w, &mut flora);
    let ps = all_pods(&fauna);
    assert_eq!(ps.len(), 1, "dense: taken whole");
    assert_eq!((ps[0].count, ps[0].state), (n, PodState::Flying { goal: Some(LarvaHost::Stand(idb)) }), "to the row's next tree");
    for _ in 0..20 {
        motion(&mut fauna, &w, &mut flora);
    }
    let ps = all_pods(&fauna);
    assert_eq!((ps.len(), ps[0].count, ps[0].state), (1, n, PodState::Settled { host: LarvaHost::Stand(idb) }), "it lands there whole");

    // Sparse and mixed: the same total leaf over three species.
    let mut flora = Flora::new(flora_config());
    let (a, ida) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
    let mut hosts = Vec::new();
    for &(x, z, s) in &mixed {
        let (site, id) = plant(&mut flora, &w, x, z, s);
        thin_to(&mut flora, site, (h + 0.5) * per);
        assert!(edible(&flora, site) >= (h - 0.5) * per, "fixture: the {s:?} keeps about H heads' leaf");
        hosts.push(LarvaHost::Stand(id));
    }
    let mut fauna = Fauna::new(config(knobs));
    let p = settled_on(&fauna, &w, &flora, ida, a, n);
    add(&mut fauna, p);
    thin_to(&mut flora, a, 0.0);
    ecology(&mut fauna, &w, &mut flora);
    let ps = all_pods(&fauna);
    assert!(ps.len() >= 2 && ps.len() <= 3, "sparse: split into 2..=3 parts, got {}", ps.len());
    assert_eq!(ps.iter().map(|p| p.count).sum::<u32>(), n, "every head placed");
    let mut goals = Vec::new();
    for p in &ps {
        let PodState::Flying { goal: Some(g) } = p.state else { panic!("each part flies to a host: {:?}", p.state) };
        assert!(hosts.contains(&g), "to a sparse host");
        assert!(p.count >= 3, "no part under the minimum ({})", p.count);
        assert!(f64::from(p.count) <= h, "no part more than its host's spare ({} > {h})", p.count);
        goals.push(g);
    }
    goals.sort();
    goals.dedup();
    assert_eq!(goals.len(), ps.len(), "each part to a different host");
}

/// **Flight never enters rock.** A pod flies toward a point beyond a rock wall that spans the
/// world's depth (up to 3.75 m, under the world's 8 m top): every segment it flies, sampled at
/// a sixteenth of a voxel, stays in the air, and it gets over the wall to its point.
#[test]
fn flight_never_enters_a_solid_voxel_and_gets_over_a_wall() {
    let mut w = soil_world(false, 32, Topology::Ring);
    for z in 0..32u32 {
        for y in 3..=14u32 {
            w.apply(WorldCommand::SetMaterial { x: 16, y, z, material: Material::Rock });
        }
    }
    let mut flora = Flora::new(flora_config());
    let mut fauna = Fauna::new(config(|r, _| r.death_per_s = 0.0));
    let r = fauna.config().rimling;
    let start = [12.5 * V, SURFACE + r.cruise_height_m, 10.5 * V];
    let to = [20.5 * V, SURFACE + r.band_min_m.max(0.0) + 0.1, 10.5 * V];
    let mut p = pod(&fauna, 20, start, PodState::Flying { goal: None }, None);
    p.trip.to = to;
    let id = add(&mut fauna, p);
    let mut reached = false;
    for k in 0..80 {
        motion(&mut fauna, &w, &mut flora);
        let q = fauna.view().pods.get(id).expect("the pod").clone();
        assert!(q.pos.iter().all(|c| c.is_finite()), "step {k}: a finite place");
        for i in 0..=64 {
            let f = f64::from(i) / 64.0;
            let s = [
                q.prev_pos[0] + f * wrapped(q.prev_pos[0], q.pos[0], 32.0 * V),
                q.prev_pos[1] + f * (q.pos[1] - q.prev_pos[1]),
                q.prev_pos[2] + f * (q.pos[2] - q.prev_pos[2]),
            ];
            assert!(!in_rock(&w, s), "step {k}: the segment {:?} -> {:?} passes through rock at {s:?}", q.prev_pos, q.pos);
        }
        if (q.pos[0] - to[0]).hypot(q.pos[2] - to[2]) < 0.05 {
            reached = true;
            break;
        }
    }
    assert!(reached, "the pod gets over the wall to its point");
}

/// **Flight wraps at both seams.** On a torus 8 m a side, a pod at `(7.8, 7.8)` bound for
/// `(0.3, 0.3)` is 0.71 m away across both seams (and 10 m the long way): it crosses both
/// seams, its place always inside the world, the wrapped distance falling every step, and is
/// at its point within 5 steps of 0.3 m (`cruise_m_s · pod_move_s` at the defaults).
#[test]
fn flight_wraps_at_both_seams_the_short_way() {
    let w = soil_world(false, 16, Topology::Torus);
    let mut flora = Flora::new(flora_config());
    let mut fauna = Fauna::new(config(|r, _| {
        r.death_per_s = 0.0;
        r.cruise_m_s = 1.2;
        r.pod_move_s = 0.25;
    }));
    let side = 32.0 * V;
    let y = SURFACE + 0.5;
    let to = [0.3, y, 0.3];
    let mut p = pod(&fauna, 20, [side - 0.2, y, side - 0.2], PodState::Flying { goal: None }, None);
    p.trip.to = to;
    let id = add(&mut fauna, p);
    let dist = |q: [f64; 3]| wrapped(q[0], to[0], side).hypot(wrapped(q[2], to[2], side));
    let mut d = dist(fauna.view().pods.get(id).unwrap().pos);
    assert!(d < 0.75, "fixture: the short way is under 0.75 m");
    for k in 0..5 {
        motion(&mut fauna, &w, &mut flora);
        let q = fauna.view().pods.get(id).unwrap().pos;
        assert!((0.0..side).contains(&q[0]) && (0.0..side).contains(&q[2]), "step {k}: inside the world: {q:?}");
        let dn = dist(q);
        assert!(dn < d || dn < 1e-9, "step {k}: closer the short way ({dn} after {d})");
        d = dn;
    }
    let q = fauna.view().pods.get(id).unwrap().pos;
    assert!(d < 0.05, "at its point: {d} m off");
    assert!(q[0] < 1.0 && q[2] < 1.0, "across both seams: {q:?}");
}

/// **A pod landing on a host joins the pod settled there, keeping every age bin and every
/// store; a merge over the bin cap never makes old heads younger.** Five distinct ages under a
/// cap of eight: all five kept, heads and stores added exactly. Under a cap of two: every head's
/// birth time is no later than before (head by head, oldest first), the oldest kept.
#[test]
fn a_landing_pod_joins_the_settled_pod_keeping_ages_and_stores() {
    let w = flat(true);
    let mut flora = Flora::new(flora_config());
    let (site, id) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
    let mut fauna = Fauna::new(config(|r, _| {
        r.death_per_s = 0.0;
        r.pod_age_bins = 8;
    }));
    let mut a = settled_on(&fauna, &w, &flora, id, site, 20);
    a.ages = vec![AgeBin { count: 10, born_s: 0.0 }, AgeBin { count: 10, born_s: 100.0 }];
    let host_at = a.pos;
    let mut b = pod(&fauna, 15, [host_at[0] + 0.1, host_at[1], host_at[2]], PodState::Flying { goal: Some(LarvaHost::Stand(id)) }, Some(site));
    b.trip.to = host_at;
    b.ages = vec![AgeBin { count: 5, born_s: 50.0 }, AgeBin { count: 5, born_s: 200.0 }, AgeBin { count: 5, born_s: 300.0 }];
    b.dose = 3e-7;
    let (sa, sb) = (a.clone(), b.clone());
    add(&mut fauna, a);
    add(&mut fauna, b);
    motion(&mut fauna, &w, &mut flora);
    let ps = all_pods(&fauna);
    assert_eq!(ps.len(), 1, "one pod on the host");
    let m = &ps[0];
    assert_eq!((m.count, m.state), (35, PodState::Settled { host: LarvaHost::Stand(id) }));
    let mut bins: Vec<(u32, f64)> = m.ages.iter().map(|x| (x.count, x.born_s)).collect();
    bins.sort_by(|x, y| x.1.total_cmp(&y.1));
    assert_eq!(bins, vec![(10, 0.0), (5, 50.0), (10, 100.0), (5, 200.0), (5, 300.0)], "every age bin kept");
    for (name, got, want) in [
        ("body", m.body, sa.body + sb.body),
        ("reserve", m.reserve, sa.reserve + sb.reserve),
        ("mineral", m.mineral, sa.mineral + sb.mineral),
        ("energy", m.energy, sa.energy + sb.energy),
        ("dose", m.dose, sa.dose + sb.dose),
    ] {
        assert!(rel(got, want, 1e-12), "the {name} adds: {got} against {want}");
    }

    // Over the cap: never younger, head by head.
    let heads = |p: &RimlingPod| -> Vec<f64> {
        let mut v: Vec<f64> = p.ages.iter().flat_map(|b| std::iter::repeat_n(b.born_s, b.count as usize)).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let mut before = heads(&sa);
    before.extend(heads(&sb));
    before.sort_by(f64::total_cmp);
    let mut c = sa.clone();
    pods::merge(&mut c, sb.clone(), 2);
    assert!(c.ages.len() <= 2, "at most the cap's bins: {:?}", c.ages);
    let after = heads(&c);
    assert_eq!(after.len(), before.len(), "every head in a bin");
    assert!(after.iter().zip(&before).all(|(a, b)| a <= b), "no head made younger: {after:?} against {before:?}");
    assert_eq!(after[0], 0.0, "the oldest kept");
}

/// **Deaths go to litter, never carrion or remains.** A flying pod whose reserve is gone and
/// whose unfed clock has reached `starve_s` dies whole at its next pod step: its matter, less
/// that step's upkeep (respired), goes to the litter of the face under it; no carrion, no
/// remains.
#[test]
fn a_starved_flying_pod_dies_to_the_litter_under_it_never_carrion_or_remains() {
    let w = flat(true);
    let mut flora = Flora::new(flora_config());
    let mut fauna = Fauna::new(config(|r, _| r.death_per_s = 0.0));
    let starve = fauna.config().rimling.starve_s;
    let r = fauna.config().rimling;
    let at = [10.5 * V, SURFACE + r.cruise_height_m, 10.5 * V];
    let mut p = pod(&fauna, 20, at, PodState::Flying { goal: None }, None);
    let sc = fauna.config().founder(RL).core;
    p.reserve = 0.0;
    p.mineral = sc.n_tissue * p.body;
    p.energy = sc.energy_density * p.body;
    p.unfed_s = starve;
    p.ages[0].born_s = 0.0;
    let organic = p.organic();
    add(&mut fauna, p);
    let below = Site { x: 10, y: 2, z: 10 };
    let (l0, c0, r0) = (litter_at(&flora, below), carrion_all(&flora), fauna.view().ledger.respired_out);
    ecology(&mut fauna, &w, &mut flora);
    assert!(all_pods(&fauna).is_empty(), "the starved pod dies whole");
    let v = fauna.view();
    assert_eq!(v.ledger.rimling.adults_died[pods::ADULT_STARVED].heads, 20.0, "booked starved");
    let litter = litter_at(&flora, below) - l0;
    let respired = v.ledger.respired_out - r0;
    assert!(rel(litter + respired, organic, 1e-9), "all its matter to litter or respired ({litter} + {respired} of {organic})");
    assert!(litter > 0.9 * organic, "most of it to the litter under it ({litter} of {organic})");
    assert_eq!(carrion_all(&flora), c0, "never carrion");
    assert!(v.remains.is_empty(), "never remains");
}

// ------------------------------------------------------------------ eaters

/// A hungry, awake lanternjaw at `(16, 16)` with its lure lit (`lit`) or dark: its id.
fn jaw(fauna: &mut Fauna, w: &World, lit: bool) -> u64 {
    assert!(fauna.apply(
        w,
        Command::IntroduceFounder { x: 16, z: 16, founder: Founder::Lanternjaw, stores: StartingStores::HUNGRY, heading_rad: 0.0 }
    ));
    let id = fauna.animals()[0].id;
    fauna.lane(|cx| {
        let a = &mut cx.animals[0];
        a.founder_state.lure = if lit { 1.0 } else { 0.0 };
        a.eating = true;
        a.strike = None;
        if a.state == crate::State::Asleep {
            a.state = crate::State::Resting;
        }
    });
    id
}

/// **A lit lure draws a flying pod and its strike takes exactly one head.** A pod within the
/// lure's draw but outside its strike, bound away from it, moves toward a lit lure and away
/// from a dark one. A pod within the strike loses exactly one head and one head's share
/// (one over its heads) of its organic matter, mineral and energy, which go into the jaw.
#[test]
fn a_lit_lure_draws_a_pod_a_dark_one_does_not_and_a_strike_takes_one_heads_share() {
    let w = flat(true);
    let run = |lit: bool| -> (f64, f64, Option<RimlingPod>, RimlingPod, f64) {
        let mut flora = Flora::new(flora_config());
        let mut fauna = Fauna::new(config(|r, _| r.death_per_s = 0.0));
        jaw(&mut fauna, &w, lit);
        let probe = {
            let mut f2 = Fauna::new(config(|_, _| {}));
            jaw(&mut f2, &w, true);
            crate::light::pod_lures(&f2, &w.view())
        };
        assert_eq!(probe.len(), 1, "fixture: a lit jaw shows one lure");
        let l = probe[0].at;
        let r = fauna.config().rimling;
        assert!(r.lure_draw_m > 2.0 * r.lure_strike_m + 2.0 * r.cruise_m_s * r.pod_move_s, "fixture: the draw clears the strike by two steps");
        let d0 = 0.5 * (r.lure_draw_m + r.lure_strike_m) + r.cruise_m_s * r.pod_move_s;
        let mut far = pod(&fauna, 20, [l[0], l[1], l[2] + d0], PodState::Flying { goal: None }, None);
        far.trip.to = [l[0], l[1], l[2] + d0 + 5.0];
        let mut near = pod(&fauna, 20, [l[0] + 0.5 * r.lure_strike_m, l[1], l[2]], PodState::Flying { goal: None }, None);
        near.trip.to = [l[0] + 5.0, l[1], l[2]];
        let before = near.clone();
        let (pf, pn) = (add(&mut fauna, far), add(&mut fauna, near));
        let s0 = fauna.view().ledger.swallowed.organic;
        motion(&mut fauna, &w, &mut flora);
        let v = fauna.view();
        let f = v.pods.get(pf).expect("the far pod").pos;
        let d = (f[0] - l[0]).hypot(f[1] - l[1]).hypot(f[2] - l[2]);
        (d0, d, v.pods.get(pn).cloned(), before, v.ledger.swallowed.organic - s0)
    };
    let (d0, d, near, before, swallowed) = run(true);
    assert!(d < d0, "lit: the far pod is drawn in ({d} from {d0})");
    let near = near.expect("the struck pod keeps 19 heads");
    assert_eq!(near.count, 19, "one head taken");
    for (name, got, want) in [
        ("organic", near.organic(), before.organic() * 19.0 / 20.0),
        ("mineral", near.mineral, before.mineral * 19.0 / 20.0),
        ("energy", near.energy, before.energy * 19.0 / 20.0),
    ] {
        assert!(rel(got, want, 1e-12), "{name}: one head's share leaves ({got} against {want})");
    }
    assert!(rel(swallowed, before.organic() / 20.0, 1e-9), "into the jaw ({swallowed})");
    let (d0, d, near, _, swallowed) = run(false);
    assert!(d > d0, "dark: it keeps its way, away ({d} from {d0})");
    assert_eq!(near.map(|p| p.count), Some(20), "dark: no strike");
    assert_eq!(swallowed, 0.0);
}

/// **The seedporter reaches young on a low stand that is not a vaulttree.** A grounded
/// seedporter standing on a springturf stand (the ground cover in stand mode) holding exposed
/// young finds them; without young it finds none.
#[test]
fn a_seedporter_reaches_young_on_a_low_stand_of_any_species() {
    let w = flat(true);
    let mut flora = Flora::new(flora_config());
    let (site, id) = plant(&mut flora, &w, 20, 20, Plant::Springturf);
    let mut fauna = Fauna::new(config(|_, _| {}));
    assert!(fauna.apply(&w, Command::IntroduceFounder { x: 20, z: 20, founder: Founder::Seedporter, stores: StartingStores::HUNGRY, heading_rad: 0.0 }));
    let a = fauna.animals()[0];
    let phys = *fauna.config().founder(Founder::Seedporter);
    assert_eq!(a.mobility.mode, crate::MobilityMode::Ground, "fixture: grounded");
    assert_eq!(crate::step::glider_larva_in_reach(&fauna, &w.view(), &flora.view(), &a, &phys), None, "no young yet");
    let body = mid_body(&fauna);
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Stand(id), site, None, young(&fauna, 60.0, body, 60.0));
    let got = crate::step::glider_larva_in_reach(&fauna, &w.view(), &flora.view(), &a, &phys).map(|(h, _)| h);
    assert_eq!(got, Some(LarvaHost::Stand(id)), "its mouth reaches the young on the springturf");
}

/// **The tree-guard colony takes young on its own tree only, never a neighbour's and never
/// soil eggs.** Young on its tree, on a vaulttree and on a bloomcrown within its forage reach,
/// eggs in the soil under its tree: one colony step takes some of its own tree's young and
/// leaves the neighbours' young and every egg. The control (the rule switched off) shows the
/// fixture can tell: then the neighbours lose young too.
#[test]
fn the_colony_takes_young_on_its_own_tree_only_never_a_neighbours_or_the_eggs() {
    let w = flat(true);
    let run = |home_only: bool| -> (f64, f64, f64, u64) {
        let mut flora = Flora::new(flora_config());
        let (home_site, home) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
        let (tree_site, tree) = plant(&mut flora, &w, 14, 10, Plant::Vaulttree);
        let (bloom_site, bloom) = plant(&mut flora, &w, 10, 14, Plant::Bloomcrown);
        let mut c = config(|_, t| {
            t.death_per_s = 0.0;
            t.period_s = 1e9;
        });
        c.colony.hunt_home_only = home_only;
        c.colony.worker_death_per_s = 0.0;
        c.colony.sap_workers_per_m2 = 0.0;
        c.colony.swarm_per_h = 0.0;
        c.colony.forage_m = 4.0;
        let mut fauna = Fauna::new(c);
        let body = mid_body(&fauna);
        for (h, s) in [(home, home_site), (tree, tree_site), (bloom, bloom_site)] {
            fauna.introduce_larvae(RL, LarvaHost::Stand(h), s, None, young(&fauna, 150.0, body, 60.0));
        }
        place_eggs(&mut fauna, home_site, 30, 0.0);
        let id = fauna
            .introduce_colony(&w, &flora, LarvaHost::Stand(home), crate::colony::ColonyStart { workers: 400.0, pool_workers: 0.0 })
            .expect("fixture: a colony on the tree");
        let teachers = fauna.config().teachers;
        assert!(fauna.set_controller(id, crate::heuristic(Founder::Colony, teachers)));
        let s = crate::colony::stride_ticks(fauna.config()).max(1);
        fauna.tick = (fauna.tick / s + 1) * s;
        let mut born = Vec::new();
        fauna.lane(|cx| crate::colony::step(cx, &w.view(), &mut flora, &mut born));
        (on(&fauna, LarvaHost::Stand(home)), on(&fauna, LarvaHost::Stand(tree)), on(&fauna, LarvaHost::Stand(bloom)), eggs_now(&fauna))
    };
    let (home, tree, bloom, eggs) = run(true);
    assert!(home < 150.0, "it takes young on its own tree ({home})");
    assert_eq!((tree, bloom), (150.0, 150.0), "none on the vaulttree or the bloomcrown beside it");
    assert_eq!(eggs, 30, "none of the soil eggs");
    let (_, tree, bloom, eggs) = run(false);
    assert!(tree < 150.0 || bloom < 150.0, "control: with the rule off a neighbour loses young ({tree}, {bloom})");
    assert_eq!(eggs, 30, "control: still no eggs");
}

/// **The bellwing never eats rimlings.** Its diet does not take larvae (the rimling's young
/// and caught adults are taken as larva prey), and a hungry bellwing beside a tree holding
/// young and a settled pod, run 200 ticks, makes no larva bite and catches no rimling.
#[test]
fn the_bellwing_never_eats_rimlings() {
    let w = flat(true);
    let mut flora = Flora::new(flora_config());
    let (site, id) = plant(&mut flora, &w, 10, 10, Plant::Vaulttree);
    let mut fauna = Fauna::new(config(|r, t| {
        r.death_per_s = 0.0;
        r.hop_s = 1e9;
        r.lay_every_s = 1e9;
        t.death_per_s = 0.0;
    }));
    let phys = *fauna.config().founder(Founder::Bellwing);
    assert!(!phys.eating_diet().eats(Food::Larva), "the bellwing's diet takes no larvae");
    assert!(!crate::treecheck::seeks_larvae(&fauna, &phys), "it looks for none");
    let body = mid_body(&fauna);
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Stand(id), site, None, young(&fauna, 60.0, body, 60.0));
    let p = settled_on(&fauna, &w, &flora, id, site, 40);
    add(&mut fauna, p);
    assert!(fauna.apply(&w, Command::IntroduceFounder { x: 11, z: 10, founder: Founder::Bellwing, stores: StartingStores::HUNGRY, heading_rad: 0.0 }));
    for _ in 0..200 {
        fauna.step_with(&w, &mut flora, 1);
    }
    let v = fauna.view();
    assert_eq!(v.ledger.bites_by_founder_food[Founder::Bellwing.index()][Food::Larva.index()], 0, "no larva bite");
    assert_eq!(v.ledger.rimling.caught, 0, "no rimling caught");
    let l = v.ledger.larva;
    assert_eq!((l.eaten_seedporter, l.eaten_browser, l.eaten_colony), (0.0, 0.0, 0.0), "no young eaten");
}

// ------------------------------------------------------------------ conservation

/// **Organic matter, mineral and energy are conserved over the whole cycle.** Founded eggs,
/// young (some ready to emerge) and pods on four trees; a shower at tick 100; 420 ticks of the
/// layer's real step. Each tick, read from the stocks themselves (both layers' totals) plus the
/// sinks (respired matter and its heat, matter removed or decomposed): each currency is what it
/// was after founding. And the cycle ran: eggs hatched, young emerged into pods, pods laid,
/// lifted and died, and leaf was eaten.
#[test]
fn organic_mineral_and_energy_are_conserved_over_the_whole_cycle() {
    let w = flat(true);
    let moist = moisture(&w, 10, 10);
    let mut flora = Flora::new(flora_config());
    let trees = [
        plant(&mut flora, &w, 10, 10, Plant::Vaulttree),
        plant(&mut flora, &w, 12, 10, Plant::Vaulttree),
        plant(&mut flora, &w, 10, 13, Plant::Bloomcrown),
        plant(&mut flora, &w, 14, 14, Plant::Vaulttree),
    ];
    let mut fauna = Fauna::new(config(|r, _| {
        r.hop_s = 6.0;
        r.lay_every_s = 2.0;
        r.egg_mature_s = 3.0;
        r.death_per_s = 0.02;
        r.egg_hatch_moisture = 0.5 * moist;
        r.lay_moisture_min = 0.0;
        r.lay_reserve_floor = 0.0;
    }));
    let plan = RimlingFounding { require_damp_soil: false, head_limit: usize::MAX, near: Some((11.0 * V, 11.0 * V, 2.0)), egg_cells: 2, eggs_per_cell: 30, young_hosts: 2, young_per_host: 20.0, pods: 2, heads_per_pod: 40 };
    let got = fauna.found_rimlings(&w, &flora, &plan);
    assert!(got.eggs > 0 && got.young > 0.0 && got.pods > 0, "fixture: every stage founded: {got:?}");
    let (_, target) = crate::larva::emerge_size(&fauna, RL).expect("a larva lineage");
    let period = fauna.config().founder(RL).larva.unwrap().period_s;
    let (s, id) = trees[3];
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Stand(id), s, None, young(&fauna, 30.0, 0.999 * target, period));
    let leaf0: f64 = trees.iter().map(|&(s, _)| edible(&flora, s)).sum();
    let totals = |fauna: &Fauna, flora: &Flora| -> [f64; 3] {
        let v = fauna.view();
        let fv = flora.view();
        let l = v.ledger;
        [
            v.organic() + fv.organic() + l.respired_out + l.removed_organic_out + l.decomposed_organic_out - l.introduced_organic_in,
            v.mineral() + fv.mineral() + l.removed_mineral_out - l.introduced_mineral_in,
            v.energy() + fv.energy() + l.heat_out + l.removed_energy_out + l.decomposed_energy_out - l.introduced_energy_in,
        ]
    };
    let scale = {
        let v = fauna.view();
        [v.organic().max(1e-12), v.mineral().max(1e-12), v.energy().max(1e-12)]
    };
    let t0 = totals(&fauna, &flora);
    for k in 0..420 {
        if k == 100 {
            rain_on(&mut fauna);
        }
        fauna.step_with(&w, &mut flora, 1);
        let t = totals(&fauna, &flora);
        for (c, name) in ["organic", "mineral", "energy"].iter().enumerate() {
            // Float dust against the flora's own stocks: 1e-9 of the rimlings' stock.
            assert!((t[c] - t0[c]).abs() <= 1e-9 * (scale[c] + t0[c].abs() * 1e-3), "tick {k}: {name} drifts by {}", t[c] - t0[c]);
        }
    }
    let v = fauna.view();
    let b = v.ledger.rimling;
    assert!(b.eggs_hatched.heads > 0.0, "eggs hatched");
    assert!(b.adults_emerged.heads > 0.0, "young emerged into pods");
    assert!(b.adults_laid.heads > 0.0, "pods laid");
    assert!(b.lifts > 0, "pods lifted");
    assert!(b.adults_died.iter().map(|f| f.heads).sum::<f64>() > 0.0, "adults died");
    let leaf1: f64 = trees.iter().map(|&(s, _)| edible(&flora, s)).sum();
    assert!(leaf1 < leaf0, "leaf was eaten");
    assert!(v.remains.is_empty(), "no remains");
}
