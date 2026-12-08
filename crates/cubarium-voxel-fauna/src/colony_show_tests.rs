//! **COLONY-SHOW-TESTS: the colony's presenter hooks**, written against the interface in
//! `runs/bw-colony/show/brief.md` ("The interface"), not against the implementation's output.
//!
//! - `colony::grounds` agrees with the hunt (`colony::hazards`) and is a pure read;
//! - `ColonyEvent::Deterred` is recorded once per deterred bite (the full deterrence too),
//!   never for an undeterred bite or a seedporter's;
//! - `ColonyEvent::Bud` names the daughter as it stands in the view, its mother, both hosts
//!   and the step's tick;
//! - the events are never saved and change no sim number;
//! - the list is bounded by `COLONY_EVENT_CAP`, newest kept, oldest first.
//!
//! Fixture values are labelled `fixture:`; no tuned default is pinned. Fixtures are trimmed
//! copies of `colony_tests.rs` / `colony_fix_tests.rs` (their helpers are private there).

use super::*;

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material};
use cubarium_voxel_flora::{Command as FloraCommand, FloraConfig, Species as Plant};

use crate::colony::{self, COLONY_EVENT_CAP, ColonyEvent, ColonyStart, ColonyTable};
use crate::intent::{self, menu_of};
use crate::larva::{Cohort, LarvaHost};
use crate::{Actions, BodyActions, Controller, Decision, DecisionInput, FaunaConfig, Pose, Response, StartingStores};

const V: f64 = 0.25;
const COL: Founder = Founder::Colony;
const BW: Founder = Founder::Bellwing;
const LS: Founder = Founder::Loftstrider;
const SP: Founder = Founder::Seedporter;
const EAST: f64 = std::f64::consts::FRAC_PI_2;

// ------------------------------------------------------------------ fixtures

/// A plain with soil at `y = 1..=2` at field capacity, day clock off.
fn world(width: u32, depth: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 64,
        depth,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// No vaulttree nuts and no induced defence.
fn flora_config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.vaulttree.fruit_per_s = 0.0;
    c.vaulttree.fruit_cap = 0.0;
    for sp in Plant::ALL {
        c.species_mut(sp).defence_per_bite = 0.0;
    }
    c
}

/// A full-grown, crowned vaulttree on `(x, z)`: its site and stand id.
fn vaulttree(flora: &mut Flora, world: &World, x: i64, z: u32) -> (Site, u64) {
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: seed a vaulttree");
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == z).expect("the stand");
    assert!(crate::larva::stand_hosts(&fv, s), "fixture: a crowned vaulttree hosts larvae");
    (s.site, s.id)
}

fn with_colony(f: impl Fn(&mut ColonyTable)) -> FaunaConfig {
    let mut c = crate::larva::insect_config();
    f(&mut c.colony);
    c
}

/// **fixture:** the bellwing's larvae neither die, crowd, nor emerge.
fn frozen_larvae(c: &mut FaunaConfig) {
    let mut t = crate::larva::insect_life(&mut c.founders[BW.index()]);
    t.death_per_s = 0.0;
    t.crowd_death_per_s = 0.0;
    t.period_s = 1.0e9;
    c.founders[BW.index()].larva = Some(t);
}

/// **fixture:** the colony's records switch at once.
fn prompt(c: &mut FaunaConfig) {
    c.founders[COL.index()].intent.hold_s = 0.0;
    c.founders[COL.index()].intent.switch_margin = 0.0;
}

fn colony_on(fauna: &mut Fauna, world: &World, flora: &Flora, host: LarvaHost, workers: f64) -> u64 {
    fauna
        .introduce_colony(world, flora, host, ColonyStart { workers, pool_workers: 0.0 })
        .expect("fixture: a colony on a live host")
}

fn keeper_on(fauna: &mut Fauna, world: &World, flora: &Flora, host: LarvaHost, workers: f64) -> u64 {
    let id = colony_on(fauna, world, flora, host, workers);
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::heuristic(COL, teachers)));
    id
}

/// `count` hatched larvae on `host`, a third of the way from egg to emergence.
fn larvae(fauna: &mut Fauna, host: LarvaHost, site: Site, count: f64) {
    let sc = fauna.config().founder(BW).core;
    let (_, target) = crate::larva::emerge_size(fauna, BW).expect("a larva lineage");
    let egg = sc.reproduction.egg_organic;
    let body = egg + (target - egg) / 3.0;
    let organic = count * body;
    let c = Cohort { count, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic, age_s: sc.reproduction.incubation_s + 100.0, unfed_s: 0.0, mother: None, dose: 0.0 };
    fauna.introduce_larvae(BW, host, site, None, c);
}

fn host_count(fauna: &Fauna, host: LarvaHost) -> f64 {
    fauna.view().larvae.host(host).map_or(0.0, |h| h.count())
}

fn stride(fauna: &Fauna) -> u64 {
    colony::stride_ticks(fauna.config()).max(1)
}

/// One turn of the colony phase alone (as `colony_tests::colony_step`): daughters join the
/// layer with their founder's controller.
fn colony_step(fauna: &mut Fauna, world: &World, flora: &mut Flora) -> Vec<Animal> {
    let s = stride(fauna);
    fauna.tick = (fauna.tick / s + 1) * s;
    let mut born = Vec::new();
    fauna.lane(|cx| colony::step(cx, &world.view(), flora, &mut born));
    for a in &born {
        fauna.insert(*a);
        let _ = fauna.install_founder_controller(a.id, COL);
    }
    born
}

fn animal(fauna: &Fauna, id: u64) -> Animal {
    *fauna.view().animal(id).expect("the body is alive")
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-9 * got.abs().max(want.abs()).max(1e-12), "{what}: {got} against {want}");
}

fn events(fauna: &Fauna) -> Vec<ColonyEvent> {
    fauna.view().colony_events.to_vec()
}

fn deterred(fauna: &Fauna) -> Vec<ColonyEvent> {
    events(fauna).into_iter().filter(|e| matches!(e, ColonyEvent::Deterred { .. })).collect()
}

fn buds(fauna: &Fauna) -> Vec<ColonyEvent> {
    events(fauna).into_iter().filter(|e| matches!(e, ColonyEvent::Bud { .. })).collect()
}

/// A brain that holds one intent with fixed body actions at every sample.
#[derive(Clone)]
struct Hold {
    intent: usize,
    body: BodyActions,
}

impl Controller for Hold {
    fn drive(&mut self, _o: &[f64]) -> Response {
        Response::Body(Actions::REST, self.body)
    }
    fn reset(&mut self) {}
    fn decide(&mut self, _o: &[f64], _input: &DecisionInput<'_>) -> (Response, Option<Decision>) {
        let mut proposal = [0.0; intent::MAX_MENU];
        proposal[self.intent] = 1.0;
        (Response::Body(Actions::REST, self.body), Some(Decision { intent: self.intent, subject: None, proposal, ..Decision::default() }))
    }
}

// ------------------------------------------------------------------ 1-2. grounds

/// **fixture:** the reach the ground cases are laid out against (16 voxels).
const REACH_M: f64 = 4.0;

fn ring_m(world: &World) -> f64 {
    f64::from(world.config().width) * world.config().voxel_m
}

/// Wrapped horizontal distance between two sites' column centres, metres.
fn site_distance(world: &World, a: Site, b: Site) -> f64 {
    let ring = ring_m(world);
    let dx = ((f64::from(a.x) - f64::from(b.x)) * V).rem_euclid(ring);
    let dx = dx.min(ring - dx);
    let dz = (f64::from(a.z) - f64::from(b.z)) * V;
    (dx * dx + dz * dz).sqrt()
}

/// A 16 m ring, four crowned vaulttrees on one row, seeded H (`x = 30`) first so H's stand id
/// is the lowest: nest A (`x = 16`), nest B (`x = 24`), H (1.5 m from B, 3.5 m from A) and F
/// (`x = 50`, beyond every other tree's reach, wrapped). Colonies A (140 workers), B (60) and
/// C on F (100), introduced in that order. Larvae on A, B and H only, so C's territory holds
/// no larva host. Attack on, the other colony flows off, the larvae frozen.
/// Returns `(world, flora, fauna, [a, b, c], [A, B, H, F] hosts)`.
fn ground_world() -> (World, Flora, Fauna, [u64; 3], [(Site, LarvaHost); 4]) {
    let world = world(64, 16);
    let mut flora = Flora::new(flora_config());
    let h = vaulttree(&mut flora, &world, 30, 8);
    let a = vaulttree(&mut flora, &world, 16, 8);
    let b = vaulttree(&mut flora, &world, 24, 8);
    let f = vaulttree(&mut flora, &world, 50, 8);
    let trees = [a, b, h, f].map(|t| (t.0, LarvaHost::Stand(t.1)));
    let mut cfg = with_colony(|t| {
        t.worker_death_per_s = 0.0;
        t.sap_workers_per_m2 = 0.0;
        t.swarm_per_h = 0.0;
        t.forage_m = REACH_M;
    });
    frozen_larvae(&mut cfg);
    let mut fauna = Fauna::new(cfg);
    let reach = fauna.config().colony.forage_m;
    let d = |i: usize, j: usize| site_distance(&world, trees[i].0, trees[j].0);
    assert!(d(0, 2) < reach && d(1, 2) < d(0, 2), "fixture: H is in A's reach and nearer B");
    assert!((0..3).all(|k| d(3, k) > reach), "fixture: F is beyond every other tree's reach");
    assert!(trees[2].1 < trees[1].1, "fixture: H precedes B's home in host order");
    let ids = [(0, 140.0), (1, 60.0), (3, 100.0)].map(|(k, w)| keeper_on(&mut fauna, &world, &flora, trees[k].1, w));
    for (k, n) in [(0, 80.0), (1, 100.0), (2, 120.0)] {
        larvae(&mut fauna, trees[k].1, trees[k].0, n);
    }
    (world, flora, fauna, ids, trees)
}

/// **`grounds` agrees with the hunt** (law 1). Every colony appears once, in id order, its
/// home, nest and workers its body's; C, whose territory holds no larva host, appears with no
/// hosts. Each listed host is one `hazards` gives that colony alone, at a hazard above 0,
/// with `kills_per_h` = hazard × the host's larvae × 3600 and the larva field's site; every
/// hunted host is listed. A's ground is its home only (H lies in its reach but is B's); B's
/// is its home then H, though H precedes it in host order. Catches: a colony skipped (no
/// hosts, or not the first), hosts by reach instead of territory, a missing home-first
/// reorder, kills per second or per larva, and a ground order by body place or host.
#[test]
fn grounds_list_each_colony_once_with_the_territory_and_rates_the_hunt_uses() {
    let (world, flora, fauna, [a, b, c], trees) = ground_world();
    let fv = flora.view();
    let gs = colony::grounds(&fauna.view(), &fv, &world.view());
    let mut want_ids = vec![a, b, c];
    want_ids.sort_unstable();
    assert_eq!(gs.iter().map(|g| g.colony).collect::<Vec<_>>(), want_ids, "every colony once, in id order");

    let host_of = |id: u64| gs.iter().find(|g| g.colony == id).expect("listed").hosts.iter().map(|h| h.host).collect::<Vec<_>>();
    assert_eq!(host_of(a), vec![trees[0].1], "A hunts its home only; H is B's");
    assert_eq!(host_of(b), vec![trees[1].1, trees[2].1], "B: its home first, then H");
    assert!(host_of(c).is_empty(), "C's territory holds no larva host");

    let mut listed = Vec::new();
    for g in &gs {
        let body = animal(&fauna, g.colony);
        assert_eq!(Some(g.home), body.anchor.map(|n| n.host), "home is the anchor");
        assert_eq!(g.nest, body.site, "nest is the colony body's site");
        close(g.workers, colony::workers(fauna.config(), &body), "workers");
        for hu in &g.hosts {
            let hz = colony::hazards(&fauna, &fv, hu.host);
            assert_eq!(hz.len(), 1, "one hunter on {:?}: {hz:?}", hu.host);
            assert_eq!(hz[0].0, g.colony, "the listing colony hunts {:?}: {hz:?}", hu.host);
            assert!(hz[0].1 > 0.0, "a hazard above 0: {hz:?}");
            let n = host_count(&fauna, hu.host);
            assert!(n > 0.0, "fixture: larvae on {:?}", hu.host);
            close(hu.kills_per_h, hz[0].1 * n * 3600.0, "kills_per_h = hazard × larvae × 3600");
            assert_eq!(Some(hu.site), fauna.view().larvae.host(hu.host).map(|h| h.site), "the larva field's site");
            listed.push(hu.host);
        }
    }
    for (_, host) in trees {
        let hunted = !colony::hazards(&fauna, &fv, host).is_empty();
        assert_eq!(listed.iter().filter(|&&k| k == host).count(), usize::from(hunted), "{host:?} listed iff hunted");
    }
}

/// **`grounds` is a pure read** (law 2). Two identical ground worlds; one calls `grounds`
/// (twice, the same answer) before each of three colony steps. The layers save the same bytes
/// after every step. Catches a `grounds` that writes a cache, a record or a larva count a
/// step then reads.
#[test]
fn grounds_changes_nothing_a_following_step_reads() {
    let (world, mut flora_x, mut x, ..) = ground_world();
    let (_, mut flora_y, mut y, ..) = ground_world();
    assert_eq!(x.save(), y.save(), "fixture: the twins start equal");
    for k in 0..3 {
        let g1 = colony::grounds(&x.view(), &flora_x.view(), &world.view());
        let g2 = colony::grounds(&x.view(), &flora_x.view(), &world.view());
        assert_eq!(g1, g2, "a second call gives the same grounds");
        assert!(g1.iter().any(|g| !g.hosts.is_empty()), "fixture: some colony hunts");
        colony_step(&mut x, &world, &mut flora_x);
        colony_step(&mut y, &world, &mut flora_y);
        assert!(x.save() == y.save(), "step {k}: the twin that read its grounds saves the same bytes");
    }
}

// ------------------------------------------------------------------ 3. Deterred

/// `colony_fix_tests`' bite world: a crowned vaulttree at `(20, 8)` with a colony on it (its
/// flows off), the deterrence `deter` (fixture), the colony holding `intent` with its
/// executed `defend` action `defend` (fixture), and a loftstrider at `(16, 8)` facing it, its
/// mass at the common scale. Returns `(world, flora, fauna, colony, loftstrider)`.
fn bite_world(deter: f64, defend: f64, intent: &str) -> (World, Flora, Fauna, u64, u64) {
    let world = world(40, 16);
    let mut fc = FloraConfig::default();
    fc.vaulttree.fruit_per_s = 0.0;
    fc.vaulttree.fruit_cap = 0.0;
    let mut flora = Flora::new(fc);
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 20, z: 8, species: Plant::Vaulttree, wood }));
    let host = LarvaHost::Stand(flora.view().stands[0].id);
    let mut config = crate::larva::insect_config();
    config.colony.attack_m2_per_h = 0.0;
    config.colony.worker_death_per_s = 0.0;
    config.colony.sap_workers_per_m2 = 0.0;
    config.colony.swarm_per_h = 0.0;
    config.colony.deter = deter;
    let scale = crate::COMMON_MASS_SCALE / config.founder(LS).mass_scale;
    config.founders[LS.index()].scale_mass(scale);
    let workers = config.colony.world_found_workers;
    let mut fauna = Fauna::new(config);
    let c = colony_on(&mut fauna, &world, &flora, host, workers);
    {
        let mut a = fauna.body_mut(c);
        a.intent.held = menu_of(COL).index(intent).expect("a colony intent") as _;
        a.colony.defend = defend;
    }
    assert!(fauna.apply(&world, crate::Command::IntroduceFounder { x: 16, z: 8, founder: LS, stores: StartingStores { body: 1.0, reserve: 0.0 }, heading_rad: EAST }));
    let ls = fauna.animals().last().expect("introduced").id;
    assert_ne!(ls, c, "fixture: two bodies");
    (world, flora, fauna, c, ls)
}

/// **fixture:** an arbitrary nonzero tick the bite happens at.
const BITE_TICK: u64 = 7;

/// One foliage bite by the loftstrider (body 0 while the colony is set aside), at
/// [`BITE_TICK`]: whether it ate.
fn one_bite(world: &World, flora: &mut Flora, fauna: &mut Fauna) -> bool {
    bite_as(world, flora, fauna, LS)
}

/// [`one_bite`] with the biting body's lineage read as `as_founder` for the bite (its
/// loftstrider mouth and physiology kept).
fn bite_as(world: &World, flora: &mut Flora, fauna: &mut Fauna, as_founder: Founder) -> bool {
    fauna.tick = BITE_TICK;
    let manifest = fauna.config.manifest(LS);
    let phys = *fauna.config.founder(LS);
    fauna.lane(|cx| {
        set_anchored_aside(cx);
        let i = 0;
        assert_eq!(cx.animals[i].founder, Some(LS), "fixture: the loftstrider is body 0");
        cx.animals[i].eating = true;
        cx.animals[i].founder = Some(as_founder);
        let geometry = phys.body_at(cx.animals[i].body);
        let fed = founder_feed(cx, i, &world.view(), flora, &manifest, &geometry, &phys, 1.0);
        cx.animals[i].founder = Some(LS);
        cx.animals[i].eating = false;
        restore_anchored(cx);
        fed
    })
}

/// **A deterred bite records one `Deterred`** (law 3): at a colony defending with `defend`
/// 0.5 under `deter` 0.6, a bite records exactly one event with the step's tick, the colony's
/// id, the biter's id and factor `1 − 0.6 × 0.5`, counted with the ledger's deterred bites.
/// Catches: the biter's body index or the colony's id as `biter`, the deterrence or the
/// defend action alone as the factor, a stale tick, and two events for one bite.
#[test]
fn a_bite_at_a_defending_colony_records_one_deterred_with_biter_and_factor() {
    let (deter, defend) = (0.6, 0.5);
    let (world, mut flora, mut fauna, c, ls) = bite_world(deter, defend, "defend");
    assert!(events(&fauna).is_empty(), "no events before the bite");
    let counted = fauna.view().ledger.colony.bites_deterred;
    assert!(one_bite(&world, &mut flora, &mut fauna), "fixture: a partly deterred mouth still eats");
    assert_eq!(fauna.view().ledger.colony.bites_deterred, counted + 1, "fixture: the bite counted deterred");
    let ev = events(&fauna);
    assert_eq!(ev.len(), 1, "one event for one bite: {ev:?}");
    let ColonyEvent::Deterred { tick, colony, biter, factor } = ev[0] else { panic!("a Deterred: {ev:?}") };
    assert_eq!(tick, BITE_TICK, "the bite's tick");
    assert_eq!(colony, c, "the colony's id");
    assert_eq!(biter, ls, "the biter's id");
    close(factor, 1.0 - deter * defend, "factor 1 − deter·defend");
    assert!(factor < 1.0);
}

/// **A fully deterred bite records one too** (law 3): `deter` 1 and `defend` 1, the bite
/// takes nothing but is counted deterred (the mouth could have bitten), and one `Deterred`
/// of factor 0 is recorded. Catches an event recorded only on the path that eats.
#[test]
fn a_fully_deterred_bite_records_one_deterred() {
    let (world, mut flora, mut fauna, c, ls) = bite_world(1.0, 1.0, "defend");
    let counted = fauna.view().ledger.colony.bites_deterred;
    assert!(!one_bite(&world, &mut flora, &mut fauna), "fully deterred: it eats nothing");
    assert_eq!(fauna.view().ledger.colony.bites_deterred, counted + 1, "fixture: a viable bite, counted deterred");
    let ev = events(&fauna);
    assert_eq!(ev, vec![ColonyEvent::Deterred { tick: BITE_TICK, colony: c, biter: ls, factor: 0.0 }], "one Deterred of factor 0");
}

/// **An undeterred bite records none** (law 3): the colony's `defend` action is 0.5 but it
/// holds `forage`, so it does not defend; the bite is noted at the stand and no event is
/// recorded. Catches an event per noted bite, or a test of the action without the intent.
#[test]
fn an_undeterred_bite_records_no_event() {
    let (world, mut flora, mut fauna, c, _) = bite_world(0.6, 0.5, "forage");
    assert!(!colony::defending(&animal(&fauna, c)), "fixture: not defending");
    let noted = animal(&fauna, c).colony.bites;
    assert!(one_bite(&world, &mut flora, &mut fauna), "fixture: it eats");
    assert_eq!(animal(&fauna, c).colony.bites, noted + 1, "fixture: the bite was noted at the stand");
    assert!(events(&fauna).is_empty(), "no event for an undeterred bite: {:?}", events(&fauna));
}

/// **A seedporter's bite records none** (law 3, after colony law 6): a hungry seedporter
/// perched in a stripped crown a colony defends (a brain holding `defend`), larvae there,
/// eight colony strides of the full step. It eats and the colony defends, yet no `Deterred`
/// is recorded.
#[test]
fn a_seedporter_bite_at_a_defended_crown_records_no_event() {
    let mut cfg = with_colony(|t| {
        t.attack_m2_per_h = 0.0;
        t.worker_death_per_s = 0.0;
        t.sap_workers_per_m2 = 0.0;
        t.swarm_per_h = 0.0;
    });
    frozen_larvae(&mut cfg);
    for p in &mut cfg.founders {
        p.active = crate::Activity::Always;
    }
    let world = world(40, 16);
    let mut flora = Flora::new(FloraConfig::default());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let host = LarvaHost::Stand(tree.1);
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    strip_below(&mut flora, tree.0, host, 0.8 * fauna.config().colony.deter_below);
    larvae(&mut fauna, host, tree.0, 30.0);
    let top = flora.view().layers_at(tree.0).filter(|l| l.foliage_index.is_some()).map(|l| l.cell).max().expect("a crown");
    let (x, z) = ((f64::from(tree.0.x) + 0.5) * V, (f64::from(tree.0.z) + 0.5) * V);
    assert!(fauna.apply(&world, crate::Command::IntroduceAloft { pose: Pose { x, z, heading_rad: EAST, y_m: (top + 1) as f64 * V }, founder: SP, stores: StartingStores { body: 1.0, reserve: 0.3 } }));
    let sp = fauna.animals().last().expect("introduced").id;
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(sp, crate::heuristic(SP, teachers)));
    let workers = fauna.config().colony.world_found_workers;
    let c = colony_on(&mut fauna, &world, &flora, host, workers);
    let defend = menu_of(COL).index("defend").expect("defend");
    assert!(fauna.set_controller(c, Box::new(Hold { intent: defend, body: BodyActions { defend: 1.0, ..BodyActions::default() } })));
    let mut defended = false;
    for _ in 0..8 * stride(&fauna) {
        fauna.step(&world, &mut flora);
        defended |= colony::defending(&animal(&fauna, c));
    }
    assert!(defended, "fixture: the colony defended");
    assert!(fauna.view().ledger.bites_by_founder[SP.index()] > 0, "fixture: the seedporter ate");
    assert!(deterred(&fauna).is_empty(), "no Deterred for a seedporter: {:?}", events(&fauna));
}

/// **A seedporter's foliage bite records none** (law 3, the guard itself). A seedporter at
/// defaults bites no foliage in the case above, so that case never reaches the guard; here the
/// bite world's mouth bites at the defended crown read as a seedporter's: it eats (undeterred)
/// and records nothing, while the same mouth read as a loftstrider's records one `Deterred`.
/// Catches an event recorded for every biter at a defending stand.
#[test]
fn a_foliage_bite_read_as_a_seedporters_records_no_event() {
    let (world, mut flora, mut fauna, _, _) = bite_world(0.6, 0.5, "defend");
    assert!(bite_as(&world, &mut flora, &mut fauna, SP), "fixture: it eats");
    assert!(events(&fauna).is_empty(), "no event for a seedporter's bite: {:?}", events(&fauna));
    assert!(one_bite(&world, &mut flora, &mut fauna), "fixture: it eats");
    assert_eq!(deterred(&fauna).len(), 1, "control: the same mouth as a loftstrider's is deterred");
}

/// Strip a vaulttree's foliage evenly over its layers until the colony's foliage fraction is
/// under `below` (as `colony_tests::strip_below`).
fn strip_below(flora: &mut Flora, site: Site, host: LarvaHost, below: f64) {
    for _ in 0..400 {
        let f = colony::foliage_fraction(&flora.view(), host).expect("fixture: a stand host");
        if f < below {
            assert!(f > 0.0, "fixture: some leaf is left");
            return;
        }
        let takes: Vec<(i64, f64)> = {
            let fv = flora.view();
            fv.layers(fv.stand_at(site).expect("the tree")).filter(|l| l.foliage_index.is_some()).map(|l| (l.cell, 0.05 * l.edible())).collect()
        };
        for (cell, want) in takes {
            if want > 0.0 {
                let _ = flora.take_foliage_of(site, cubarium_voxel_flora::FaceLayer::Plant, want, &(cell..=cell));
            }
        }
    }
    panic!("fixture: could not strip the crown under {below}");
}

// ------------------------------------------------------------------ 4. Bud

/// `colony_tests::bud_world` without guards: a row of three crowned vaulttrees (home, near,
/// far), a colony above its split on the home tree with its heuristic; attack and turnover
/// off, the pool filling fast (fixture).
fn bud_world() -> (World, Flora, Fauna, u64, [LarvaHost; 3]) {
    let mut cfg = with_colony(|t| {
        t.attack_m2_per_h = 0.0;
        t.worker_death_per_s = 0.0;
        t.sap_workers_per_m2 = 0.0;
        t.swarm_per_h = 36.0;
        t.bud_range_m = 0.0;
    });
    prompt(&mut cfg);
    let world = world(48, 16);
    let mut flora = Flora::new(flora_config());
    let trees = [16, 22, 34].map(|x| LarvaHost::Stand(vaulttree(&mut flora, &world, x, 8).1));
    let mut fauna = Fauna::new(cfg);
    let t = fauna.config().colony;
    let id = keeper_on(&mut fauna, &world, &flora, trees[0], t.split_workers + 3.0 * t.found_workers);
    (world, flora, fauna, id, trees)
}

/// Colony steps until the first bud: how many, and the daughter.
fn steps_to_bud(world: &World, flora: &mut Flora, fauna: &mut Fauna, limit: usize) -> (usize, Animal) {
    for n in 1..=limit {
        let born = colony_step(fauna, world, flora);
        if let Some(d) = born.first() {
            return (n, *d);
        }
        assert!(buds(fauna).is_empty(), "no Bud event before a bud");
    }
    panic!("fixture: a colony above its split with unguarded hosts buds within {limit} steps");
}

/// **A bud records one `Bud`** (law 4). Through the colony phase: exactly one event, naming
/// the step's tick, the mother, the daughter body as the view holds it (anchored to `to`, a
/// colony), `from` the mother's anchor and `to` the nearest unguarded host (law 10). Then the
/// same world through the full step (the real births path, where the daughter becomes a
/// pending spawn): the event's daughter is a body the view holds, anchored to `to`, at the
/// tick the bud was counted. Catches: `from`/`to` swapped, the daughter's index or a
/// provisional id, a tick off by one, and a missing or doubled event.
#[test]
fn a_bud_records_one_bud_naming_the_daughter_as_the_view_holds_it() {
    let (world, mut flora, mut fauna, mother, trees) = bud_world();
    let (n, d) = steps_to_bud(&world, &mut flora, &mut fauna, 400);
    let ev = buds(&fauna);
    assert_eq!(ev.len(), 1, "one Bud for one bud: {ev:?}");
    assert_eq!(ev[0], ColonyEvent::Bud { tick: fauna.tick, mother, daughter: d.id, from: trees[0], to: trees[1] });
    let held = animal(&fauna, d.id);
    assert_eq!(held.founder, Some(COL), "the daughter is a colony body");
    assert_eq!(held.anchor.map(|a| a.host), Some(trees[1]), "anchored to `to`");
    assert_eq!(animal(&fauna, mother).anchor.map(|a| a.host), Some(trees[0]), "`from` is the mother's anchor");

    // The real step: the same world to the step before the bud, then whole ticks.
    let (world, mut flora, mut fauna, mother, trees) = bud_world();
    for _ in 0..n - 1 {
        assert!(colony_step(&mut fauna, &world, &mut flora).is_empty(), "fixture: deterministic up to the bud");
    }
    let s = stride(&fauna);
    let mut budded_at = None;
    for _ in 0..3 * s {
        fauna.step(&world, &mut flora);
        if fauna.view().ledger.colony.buds > 0 {
            budded_at = Some(fauna.tick);
            break;
        }
    }
    let at = budded_at.expect("fixture: the full step buds within three strides");
    let ev = buds(&fauna);
    assert_eq!(ev.len(), 1, "one Bud: {ev:?}");
    let ColonyEvent::Bud { tick, mother: m, daughter, from, to } = ev[0] else { unreachable!() };
    assert_eq!((tick, m, from, to), (at, mother, trees[0], trees[1]));
    let held = fauna.view().animal(daughter).copied().expect("the daughter is a body the view holds");
    assert_eq!(held.founder, Some(COL));
    assert_eq!(held.anchor.map(|a| a.host), Some(to), "the view's daughter is anchored to `to`");
    assert_eq!(held.mother, Some(mother));
}

// ------------------------------------------------------------------ 5. never saved

/// **The events are never saved and change no sim number** (law 5). A bite world after one
/// deterred bite (an event standing): its snapshot loads with no events. Two loads of that
/// snapshot, one given the original's events back plus a full list of synthetic ones, step
/// two colony strides of the full step and save the same bytes. Catches a saved event list
/// (a schema leak) and any rule (the colony's defence, the loftstrider's give-up) that reads
/// the events.
#[test]
fn colony_events_are_never_saved_and_change_no_sim_number() {
    let (world, mut flora, mut fauna, c, ls) = bite_world(0.6, 0.5, "defend");
    assert!(one_bite(&world, &mut flora, &mut fauna));
    let standing = events(&fauna);
    assert_eq!(standing.len(), 1, "fixture: an event stands at the save");
    let bytes = fauna.save();
    let mut plain = Fauna::load(&bytes).expect("the layer round-trips");
    assert!(plain.view().colony_events.is_empty(), "no events after a load");
    let mut told = Fauna::load(&bytes).expect("the layer round-trips");
    for e in standing {
        told.note_colony_event(e);
    }
    for k in 0..COLONY_EVENT_CAP as u64 {
        told.note_colony_event(ColonyEvent::Deterred { tick: BITE_TICK, colony: c, biter: ls, factor: 0.0 });
        told.note_colony_event(ColonyEvent::Bud { tick: BITE_TICK, mother: c, daughter: ls + k, from: LarvaHost::Stand(0), to: LarvaHost::Stand(1) });
    }
    assert!(!told.view().colony_events.is_empty(), "fixture: the told twin holds events");
    let (mut flora_p, mut flora_t) = (flora.clone(), flora);
    for t in 0..2 * stride(&plain) + 1 {
        plain.step(&world, &mut flora_p);
        told.step(&world, &mut flora_t);
        assert_eq!(plain.view().animals, told.view().animals, "tick {t}: the bodies");
    }
    assert!(plain.save() == told.save(), "the events change no saved number");
}

// ------------------------------------------------------------------ 6. bounded

/// **The list is bounded** (law 6). Under the cap every event is kept; past it the newest
/// `COLONY_EVENT_CAP` are kept, oldest first, ticks non-decreasing. Catches a list that grows
/// without bound, keeps the oldest, or drops the newest.
#[test]
fn colony_events_keep_the_newest_cap_oldest_first() {
    let mut fauna = Fauna::new(crate::larva::insect_config());
    let ev = |k: u64| ColonyEvent::Deterred { tick: k / 3, colony: 1, biter: k, factor: 0.5 };
    for k in 0..5 {
        fauna.note_colony_event(ev(k));
    }
    assert_eq!(events(&fauna), (0..5).map(ev).collect::<Vec<_>>(), "under the cap: every event, in order");
    let over = 37u64; // fixture: past the cap by a few
    let total = COLONY_EVENT_CAP as u64 + over;
    for k in 5..total {
        fauna.note_colony_event(ev(k));
    }
    let kept = events(&fauna);
    assert_eq!(kept.len(), COLONY_EVENT_CAP, "bounded at the cap");
    assert_eq!(kept, (over..total).map(ev).collect::<Vec<_>>(), "the newest kept, oldest first");
    let ticks: Vec<u64> = kept.iter().map(|e| match *e { ColonyEvent::Deterred { tick, .. } | ColonyEvent::Bud { tick, .. } => tick }).collect();
    assert!(ticks.windows(2).all(|w| w[0] <= w[1]), "ticks non-decreasing");
}
