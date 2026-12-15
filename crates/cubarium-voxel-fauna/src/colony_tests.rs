//! **COLONY-T: the tree-guard colony's laws**, written before the code
//! (`design/colony-plan-2026-10-18.md` §10 laws 1-15, the plan's guards, the Behaviour AI
//! menu of §5 as revised, and the ~48 h life cap of §12.4). The implementation packages
//! (C1-C6, §11) build until these pass; a test found wrong is reported, never weakened.
//!
//! Laws only: every assertion is a direction, an ordering, an identity (conservation,
//! byte-equality) or a value read from config. Fixture values (larva counts, worker counts,
//! a short test lifespan, a knob switched off to isolate a mechanism) are labelled
//! `fixture:` where they are set. No default, ratio, population or world hash is pinned.
//!
//! # Wiring (for the implementer; nothing is wired yet)
//!
//! A child of `step` (as `capgnawer_tests` and `den_rest_birth_tests` are), so a case can
//! reach `step::bearing_host` and the layer's private fields. Add to `step.rs`:
//!
//! ```ignore
//! #[cfg(test)]
//! #[path = "colony_tests.rs"]
//! mod colony_tests;
//! ```
//!
//! The renderer half of law 9 is `crates/cubarium/src/voxel/colony_render_tests.rs`, and
//! the trainer half of law 14 is `crates/cubarium-search/src/es/voxel/live/colony_score_tests.rs`;
//! each carries its own wiring note.
//!
//! # The API these tests assume
//!
//! Names are the plan's where it gives one. Where it leaves a signature open the choice is
//! written here; an implementer who needs another shape reports it rather than editing a law.
//!
//! **C1 (identity + inert anchored body)**
//! - `Founder::Colony` (placeholder identifier, plan §12.1), in `Founder::ALL`.
//! - `crate::Anchor { pub host: crate::larva::LarvaHost }` (Copy, PartialEq, serde) and
//!   `Animal::anchor: Option<Anchor>` (serde default `None`).
//! - `crate::anchored(a: &Animal) -> bool` — `a.anchor.is_some()`.
//! - `Fauna::introduce_colony(&mut self, world: &World, flora: &Flora, host: LarvaHost,
//!   start: crate::colony::ColonyStart) -> Option<u64>`: a native-false, motherless colony
//!   body anchored to `host` (refused when `host` is not a live larva host), its tissue at
//!   the colony core's `n_tissue` and `energy_density`, booked `introduced_*_in`, its
//!   lifespan drawn as any introduced body's. Installs no controller (as `IntroduceFounder`).
//! - `crate::colony::ColonyStart { pub workers: f64, pub pool_workers: f64 }` — the body is
//!   `workers × worker_organic`, the swarm pool `pool_workers × worker_organic` (C1 may refuse
//!   a nonzero pool until C2 adds the pool).
//! - The anchored pose: a vaulttree host's column centre at mid-crown height
//!   (`larva::crown_band`); `site` the host's site. Never moved by any phase.
//! - `intent::PlaceKind::Host` (appended), and `intent::menu_of(Founder::Colony)`: named
//!   `forage` (`Optional(Place(Host))`), `defend` (`Nothing`), `bud` (`Nothing`), no `hold`,
//!   plus `SPARE_INTENTS` spares.
//! - `BodyActions::{focus, defend, release}: f64`, declared only by the colony's manifest
//!   (action names `focus_effort`, `defend_effort`, `release_effort`).
//! - Every hunter's prey column for `Founder::Colony` false, and `predation::is_prey_of`
//!   false for an anchored prey whatever the table says.
//! - `step::bearing_host` skips anchored bodies.
//! - No cone hit, track, scent, tremor, call, light, herding label, groom, nurse or collision
//!   from an anchored body; the renderer skips it (C1's four sites).
//! - The colony core's `lifespan_median_s` is the ~48 h cap (> 0), read here from config.
//!
//! **C2 (physiology + kills + top-up)**
//! - `FaunaConfig::colony: crate::colony::ColonyTable` (the registry's `fauna.colony.*`), with
//!   at least: `attack_m2_per_h`, `handling_s`, `colony_yield`, `worker_organic`,
//!   `worker_death_per_s`, `brood_s`, `sap_workers_per_m2`, `forage_m`, `vine_efficiency`,
//!   `min_workers`, `split_workers`, `found_workers`, `world_found_workers`, `swarm_per_h`,
//!   `deter_below`, `deter`, `leaf_m2_per_foliage`, `bud_range_m`, `big_vine_leaf`,
//!   `defend_cost` (all `f64`).
//! - `crate::colony::stride_ticks(config: &FaunaConfig) -> u64`: the colony phase's clock
//!   (the larva field's `step_s`), at least one tick.
//! - `crate::colony::step(fauna: &mut Fauna, view: &VoxelView<'_>, flora: &mut Flora,
//!   newborns: &mut Vec<Animal>)`: the colony phase, a no-op off its clock; it samples the
//!   colonies' controllers, takes, grows, turns over, defends, swarms, buds (daughters into
//!   `newborns`) and absconds. `step::reproduce` calls it right after `larva::step_field`.
//! - Readers: `colony::brood(a: &Animal) -> f64` (organic, the three stages summed),
//!   `colony::swarm_pool(a: &Animal) -> f64` (organic), `colony::workers(config:
//!   &FaunaConfig, a: &Animal) -> f64` (`body / worker_organic`), `colony::energy(a: &Animal)
//!   -> f64` (`body + brood + swarm_pool`, organic units: the trainer's `E`).
//! - `colony::hazards(fauna: &Fauna, fv: &FloraView<'_>, host: LarvaHost) -> Vec<(u64, f64)>`:
//!   the colony hunting `host` and its per-larva hazard `h_c` (per second) at the current
//!   state, as §3's table defines it; the step takes `1 − exp(−Σ h_c · dt)` of every cohort
//!   on `host` and splits it by `h_c / Σ h_c`. **Territories** (Wrysk 2026-10-19) make that
//!   at most one colony: a home is its own colony's; any other host the nearest nest's within
//!   `forage_m` (ties to the lower id), or none; a colony dying for host loss in the step
//!   owns nothing. A colony's Host slots are its territory (law 4 and the territory laws
//!   after it).
//! - `larva::colony_take(fauna: &mut Fauna, host: LarvaHost, fraction: f64) -> Option<Taken>`:
//!   `fraction` of every cohort, eggs included; booked `LarvaLedger::eaten_colony` (count) and
//!   `LarvaLedger::eaten_colony_out` (`Books`).
//! - `FaunaLedger::colony: crate::colony::ColonyLedger`, cumulative, with `sap_in`,
//!   `fruit_in`, `turnover_out`, `excess_out` (`larva::Books`; excess = a kill's matter not
//!   made brood, to the host's litter) and `buds`, `absconds`, `died_host_lost`,
//!   `bites_deterred` (`u64`).
//! - `Flora::take_sap(&mut self, site: Site, want: f64) -> Option<Taken>` from the stand's
//!   reserve, booked in both layers.
//! - `Animal::stored_organic/_mineral/_energy` count the brood and the pool.
//! - The shared `deaths` path lays an anchored body's corpse as **litter** at its host's
//!   site: no carrion, no carcass record.
//!
//! **C3 (founding + budding + abscond)**
//! - `Fauna::found_colonies(&mut self, world: &World, flora: &Flora) -> usize` — what
//!   `Founding::PerHost` calls from `habitat.rs`; the colonies founded.
//! - Budding, the swarm pool and absconding inside `colony::step`; a daughter is born
//!   `native`, `mother: Some(mother.id)`, with a newborn's lifespan draw.
//!
//! **C4 (defence)**: `colony::defending(a: &Animal) -> bool` (held intent `defend` with a
//! nonzero `defend` action); `colony::foliage_fraction(fv: &FloraView<'_>, host: LarvaHost)
//! -> Option<f64>` (the home crown's foliage fraction of §5's `Home` module); the third
//! `browse_factors` factor `(1 − deter)` on a foliage bite at a stand whose colony defends.
//!
//! **C5 (senses + brain)**: `controller::heuristic(Founder::Colony, _)` is `ColonyKeeper`; a
//! brain on a colony gets `Controller::decide` at each colony sample with the colony's Host
//! slots as its candidate rows (place rows, nearest first, the home host first at distance
//! 0); the step writes `intent.proposal`, `proposal_subject` and `sample_tick` at every
//! sample. The trainer's `body_energy` counts `colony::energy` (the search-side file).
//!
//! **C6** adds census columns and a preset: no law here reads them.

use std::sync::{Arc, Mutex};

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species as Plant, VineSeed,
};

use crate::colony::{self, ColonyStart, ColonyTable};
use crate::intent::{self, Fits, Need, PlaceKind, SPARE_INTENTS, menu_of};
use crate::larva::{Books, Cohort, LarvaHost};
use crate::{
    Actions, Activity, Anchor, Animal, BodyActions, Command, Controller, Decision, DecisionInput, Departure,
    Fauna, FaunaConfig, Founder, Pose, Response, Scripted, StartingStores,
};

const V: f64 = 0.25;
const COL: Founder = Founder::Colony;
const BW: Founder = Founder::Bellwing;
const LS: Founder = Founder::Loftstrider;
const SP: Founder = Founder::Seedporter;
const EAST: f64 = std::f64::consts::FRAC_PI_2;
const WALL_X: i64 = 6;

// ------------------------------------------------------------------ fixtures

fn voxel_config(width: u32, height: u32, depth: u32) -> VoxelConfig {
    VoxelConfig {
        width,
        height,
        depth,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    }
}

/// A plain with soil at `y = 1..=2` at field capacity (support face `y = 2`), and a rock
/// column at `x = WALL_X` on every row of `z` for vines, as `larva_tests` builds it.
fn world(width: u32, height: u32, depth: u32) -> World {
    let mut w = World::empty(voxel_config(width, height, depth));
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
        for y in 1..=12 {
            w.apply(WorldCommand::SetMaterial { x: WALL_X, y, z, material: Material::Rock });
        }
    }
    w
}

/// No vaulttree nuts and no induced defence, so a bite takes what the mouth asks.
fn flora_config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.vaulttree.fruit_per_s = 0.0;
    c.vaulttree.fruit_cap = 0.0;
    for sp in Plant::ALL {
        c.species_mut(sp).defence_per_bite = 0.0;
    }
    c
}

/// A vaulttree of `wood_fraction × wood_max` on `(x, z)`: its site and stand id.
fn vaulttree_of(flora: &mut Flora, world: &World, x: i64, z: u32, wood_fraction: f64) -> (Site, u64) {
    let wood = wood_fraction * flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: seed a vaulttree");
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == z).expect("the stand");
    (s.site, s.id)
}

/// A full-grown, crowned vaulttree with leaves: a larva host.
fn vaulttree(flora: &mut Flora, world: &World, x: i64, z: u32) -> (Site, u64) {
    let t = vaulttree_of(flora, world, x, z, 1.0);
    let fv = flora.view();
    assert!(crate::larva::stand_hosts(&fv, fv.stand_at(t.0).expect("the tree")), "fixture: a crowned vaulttree hosts larvae");
    t
}

/// A latticevine on the wall's `−x` faces, columns `z0..z0 + cols`, rows `3..3 + rows`, every
/// face leafy: its id and faces.
fn vine_patch(flora: &mut Flora, world: &World, z0: u32, cols: u32, rows: u32) -> (u64, Vec<Face>) {
    let first = Face::new(WALL_X as u32, 3, z0, FaceDir::NegX);
    let id = flora
        .seed_vine(world, VineSeed { root: Site { x: WALL_X as u32 - 1, y: 2, z: z0 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine");
    let mut faces = vec![first];
    for z in z0..z0 + cols {
        for y in 3..3 + rows {
            let f = Face::new(WALL_X as u32, y, z, FaceDir::NegX);
            if f == first {
                continue;
            }
            assert!(flora.cover_face(world, id, f, 1.0), "fixture: cover {f:?}");
            faces.push(f);
        }
    }
    (id, faces)
}

fn vine_root(flora: &Flora, id: u64) -> Site {
    flora.view().cover.vine(id).expect("the vine").root
}

/// The default table with the colony table adjusted.
fn with_colony(f: impl Fn(&mut ColonyTable)) -> FaunaConfig {
    let mut c = crate::larva::insect_config();
    f(&mut c.colony);
    c
}

/// **fixture:** the colony's own flows off — no attack, no worker death, no sap, no swarm,
/// no deterrence — so a case isolates one mechanism, or (laws 7 and 15) so the colony's only
/// possible effect on the world is its presence.
fn inert(t: &mut ColonyTable) {
    t.attack_m2_per_h = 0.0;
    t.worker_death_per_s = 0.0;
    t.sap_workers_per_m2 = 0.0;
    t.swarm_per_h = 0.0;
    t.deter = 0.0;
}

/// **fixture:** the colony's records switch at once (no hold, no margin), so a test of what
/// an intent does need not wait out the colony-scale hold.
fn prompt(c: &mut FaunaConfig) {
    c.founders[COL.index()].intent.hold_s = 0.0;
    c.founders[COL.index()].intent.switch_margin = 0.0;
}

/// **fixture:** the bellwing's larvae neither die, crowd, nor emerge, so the colony is the
/// only thing that changes their count.
fn frozen_larvae(c: &mut FaunaConfig) {
    let mut t = crate::larva::insect_life(&mut c.founders[BW.index()]);
    t.death_per_s = 0.0;
    t.crowd_death_per_s = 0.0;
    t.period_s = 1.0e9;
    c.founders[BW.index()].larva = Some(t);
}

fn table(fauna: &Fauna) -> ColonyTable {
    fauna.config().colony
}

fn worker_organic(fauna: &Fauna) -> f64 {
    table(fauna).worker_organic
}

/// A colony of `workers` (and `pool` workers in its swarm pool) on `host`: its id.
fn colony_on(fauna: &mut Fauna, world: &World, flora: &Flora, host: LarvaHost, workers: f64, pool: f64) -> u64 {
    fauna
        .introduce_colony(world, flora, host, ColonyStart { workers, pool_workers: pool })
        .expect("fixture: a colony on a live host")
}

/// ... with its heuristic, `ColonyKeeper`.
fn keeper_on(fauna: &mut Fauna, world: &World, flora: &Flora, host: LarvaHost, workers: f64, pool: f64) -> u64 {
    let id = colony_on(fauna, world, flora, host, workers, pool);
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::heuristic(COL, teachers)));
    id
}

/// `count` hatched larvae of `body` each on `host`, at the larva's tissue stoichiometry.
fn larvae(fauna: &mut Fauna, host: LarvaHost, site: Site, count: f64, body: f64) {
    let sc = fauna.config().founder(BW).core;
    let age = sc.reproduction.incubation_s + 100.0;
    let organic = count * body;
    let c = Cohort { count, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic, age_s: age, unfed_s: 0.0, mother: None, dose: 0.0 };
    fauna.introduce_larvae(BW, host, site, None, c);
}

/// `count` eggs on `host`.
fn eggs(fauna: &mut Fauna, host: LarvaHost, site: Site, count: f64) {
    let sc = fauna.config().founder(BW).core;
    let organic = count * sc.reproduction.egg_organic;
    let c = Cohort { count, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic, age_s: 0.0, unfed_s: 0.0, mother: None, dose: 0.0 };
    fauna.introduce_larvae(BW, host, site, None, c);
}

/// A mid-sized larva's tissue (a third of the way from egg to emergence).
fn larva_body(fauna: &Fauna) -> f64 {
    let (_, target) = crate::larva::emerge_size(fauna, BW).expect("a larva lineage");
    let egg = fauna.config().founder(BW).core.reproduction.egg_organic;
    egg + (target - egg) / 3.0
}

fn host_count(fauna: &Fauna, host: LarvaHost) -> f64 {
    fauna.view().larvae.host(host).map_or(0.0, |h| h.count())
}

fn stride(fauna: &Fauna) -> u64 {
    colony::stride_ticks(fauna.config()).max(1)
}

fn dt_colony(fauna: &Fauna) -> f64 {
    stride(fauna) as f64 * DT
}

/// One turn of the colony phase alone: the tick set to its next due tick, then
/// [`colony::step`]; daughters join the layer with their founder's controller, as
/// `reproduce` puts them in.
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

fn alive(fauna: &Fauna, id: u64) -> bool {
    fauna.view().animal(id).is_some()
}

fn colonies(fauna: &Fauna) -> Vec<Animal> {
    fauna.view().animals.iter().filter(|a| a.founder == Some(COL)).copied().collect()
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-9 * got.abs().max(want.abs()).max(1e-12), "{what}: {got} against {want}");
}

/// Both layers' books close.
fn layers_close(fauna: &Fauna, flora: &Flora, when: &str) {
    let av = fauna.view();
    let fv = flora.view();
    for (name, got, want) in [
        ("fauna organic", av.organic(), av.ledger.expected_organic()),
        ("fauna mineral", av.mineral(), av.ledger.expected_mineral()),
        ("fauna energy", av.energy(), av.ledger.expected_energy()),
        ("flora organic", fv.organic(), fv.ledger.expected_organic()),
        ("flora mineral", fv.mineral(), fv.ledger.expected_mineral()),
        ("flora energy", fv.energy(), fv.ledger.expected_energy()),
    ] {
        assert!((got - want).abs() <= 1e-9 * got.abs().max(1.0), "{when}: the {name} ledger must close: {got} against {want}");
    }
}

fn books(b: Books) -> [f64; 3] {
    [b.organic, b.mineral, b.energy]
}

/// A colony's stores in the three currencies (body, brood and pool, as the layer counts them).
fn stores(a: &Animal) -> [f64; 3] {
    [a.stored_organic(), a.stored_mineral(), a.stored_energy()]
}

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

/// Strip a vaulttree's foliage (a plant-layer take, so nothing is booked to a browser) until
/// the colony's foliage fraction of its crown is under `below`, keeping some leaf in every
/// layer: each foliage layer loses the same share at each pass, so the low layers a
/// loftstrider's mouth reaches keep leaf to bite. (COLONY C4 fix: the insects' take strips
/// the lowest layers first and left nothing in the loftstrider's reach.)
fn strip_below(flora: &mut Flora, site: Site, host: LarvaHost, below: f64) {
    for _ in 0..400 {
        let f = colony::foliage_fraction(&flora.view(), host).expect("fixture: a stand host");
        if f < below {
            assert!(f > 0.0, "fixture: some leaf is left to bite");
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

/// **A brain that holds one decision**: it answers `intent` (by name, from the colony's menu)
/// with the subject row `subject`, and body actions `body`, at every sample; it records the
/// decision inputs it was given.
#[derive(Clone)]
struct Hold {
    intent: usize,
    subject: Option<usize>,
    body: BodyActions,
    seen: Arc<Mutex<Vec<Seen>>>,
}

/// One decision sample as a [`Hold`] saw it.
#[derive(Clone, Debug)]
struct Seen {
    mask: Vec<bool>,
    keys: Vec<u64>,
    kinds: Vec<crate::subjects::RowKind>,
    proximity: Vec<f64>,
    valid: Vec<f64>,
}

impl Hold {
    fn new(name: &str, subject: Option<usize>, body: BodyActions) -> Hold {
        let intent = menu_of(COL).index(name).unwrap_or_else(|| panic!("the colony's menu holds {name}"));
        Hold { intent, subject, body, seen: Arc::default() }
    }
}

impl Controller for Hold {
    fn drive(&mut self, _o: &[f64]) -> Response {
        Response::Body(Actions::REST, self.body)
    }
    fn reset(&mut self) {}
    fn decide(&mut self, _o: &[f64], input: &DecisionInput<'_>) -> (Response, Option<Decision>) {
        let w = input.row_width;
        let ch = |name: &str| crate::subjects::ROW_CHANNELS.iter().position(|c| *c == name).expect("a row channel");
        let (pc, vc) = (ch("proximity"), ch("valid"));
        self.seen.lock().unwrap().push(Seen {
            mask: input.intent_mask.to_vec(),
            keys: input.keys.to_vec(),
            kinds: input.kinds.to_vec(),
            proximity: (0..input.rows()).map(|r| input.candidates[r * w + pc]).collect(),
            valid: (0..input.rows()).map(|r| input.candidates[r * w + vc]).collect(),
        });
        let mut proposal = [0.0; intent::MAX_MENU];
        proposal[self.intent] = 1.0;
        (Response::Body(Actions::REST, self.body), Some(Decision { intent: self.intent, subject: self.subject, proposal, ..Decision::default() }))
    }
}

fn hold(fauna: &mut Fauna, id: u64, h: &Hold) {
    assert!(fauna.set_controller(id, Box::new(h.clone())));
}

/// Every colony action at full strength.
fn all_on() -> BodyActions {
    BodyActions { focus: 1.0, defend: 1.0, release: 1.0, ..BodyActions::default() }
}

// ------------------------------------------------------------------ 1. the numerical response

/// **Law 1: a colony's per-larva kill rate rises with the larvae it reaches once the colony
/// has responded** (§10.1). Two equal colonies in two equal worlds, one holding more larvae
/// on its tree (each world's count held constant by topping it up, a chemostat). Within one
/// step at a fixed body the per-larva rate falls with larvae (type II) — not asserted. Once
/// the brood lag has passed, the richer colony is larger and its per-larva rate higher, while
/// neither take has saturated the step.
#[test]
fn colony_kill_rate_per_larva_rises_with_larvae_after_the_colony_responds() {
    let mut cfg = crate::larva::insect_config();
    frozen_larvae(&mut cfg);
    // fixture: no top-up, so kills are the only intake.
    cfg.colony.sap_workers_per_m2 = 0.0;
    let brood_s = cfg.colony.brood_s;
    assert!(brood_s > 0.0, "the colony has a brood lag");
    struct Arm {
        world: World,
        flora: Flora,
        fauna: Fauna,
        id: u64,
        host: LarvaHost,
        site: Site,
        target: f64,
    }
    let start = cfg.colony.world_found_workers;
    let arm = |target_count: f64| {
        let world = world(40, 64, 16);
        let mut flora = Flora::new(flora_config());
        let tree = vaulttree(&mut flora, &world, 20, 8);
        let mut fauna = Fauna::new(cfg.clone());
        let host = LarvaHost::Stand(tree.1);
        let body = larva_body(&fauna);
        larvae(&mut fauna, host, tree.0, target_count, body);
        let id = keeper_on(&mut fauna, &world, &flora, host, start, 0.0);
        Arm { world, flora, fauna, id, host, site: tree.0, target: target_count }
    };
    // fixture: larva counts.
    let mut arms = [arm(40.0), arm(160.0)];
    let dt = dt_colony(&arms[0].fauna);
    let steps_per_lag = (brood_s / dt).ceil() as usize;
    let mut rate = [0.0f64; 2];
    let mut responded_at = None;
    for step in 0..(48 * steps_per_lag) {
        for (k, a) in arms.iter_mut().enumerate() {
            let before = a.fauna.view().ledger.larva.eaten_colony;
            let n = host_count(&a.fauna, a.host);
            colony_step(&mut a.fauna, &a.world, &mut a.flora);
            let killed = a.fauna.view().ledger.larva.eaten_colony - before;
            assert!(killed < 0.5 * n, "fixture: the take never saturates the step ({killed} of {n})");
            rate[k] = killed / (n * dt);
            // The chemostat: the count back to its target at the same larva size.
            let left = host_count(&a.fauna, a.host);
            if left < a.target {
                let body = larva_body(&a.fauna);
                larvae(&mut a.fauna, a.host, a.site, a.target - left, body);
            }
        }
        if step >= steps_per_lag && rate[1] > rate[0] {
            responded_at = Some(step);
            break;
        }
    }
    let at = responded_at.expect("after the lag the richer colony's per-larva rate overtakes the poorer one's");
    let (poor, rich) = (animal(&arms[0].fauna, arms[0].id), animal(&arms[1].fauna, arms[1].id));
    assert!(rich.body > poor.body, "the richer colony grew larger by then (step {at}): {} against {}", rich.body, poor.body);
}

// ------------------------------------------------------------------ 2. starvation

/// **Law 2: a starving colony shrinks and dies below its floor** (§10.2). No larvae and no
/// top-up: at every colony step the body falls; it departs `Starved` once below `body_min`
/// (`min_workers × worker_organic`, read from config); its organic matter and mineral end in
/// the litter of its host's site, none as carrion and no carcass laid; both layers' books
/// close at every step, and the colony's own books close: its stores fall by its turnover.
#[test]
fn a_starving_colony_shrinks_and_dies_below_its_floor() {
    let mut cfg = with_colony(|t| {
        t.sap_workers_per_m2 = 0.0;
        // fixture: a fast turnover, so the case runs minutes and not hours.
        t.worker_death_per_s = std::f64::consts::LN_2 / 300.0;
    });
    prompt(&mut cfg);
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let mut fauna = Fauna::new(cfg);
    let t = table(&fauna);
    let floor = fauna.config().founder(COL).core.body_min;
    close(floor, t.min_workers * t.worker_organic, "body_min is min_workers of workers");
    // fixture: a colony a few halvings above its floor.
    let id = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(tree.1), 4.0 * t.min_workers, 0.0);
    let s0 = stores(&animal(&fauna, id));
    let ground = |fl: &Flora| fl.view().ground_at(tree.0).map(|g| (g.litter, g.litter_mineral, g.carrion)).unwrap_or_default();
    let g0 = ground(&flora);
    let s = stride(&fauna) as usize;
    // The body a colony stride ago: it is lower now, at every tick past the first stride.
    let mut bodies = vec![animal(&fauna, id).body];
    let mut steps = 0usize;
    while alive(&fauna, id) && steps < 400 * s {
        let (before, l0) = (stores(&animal(&fauna, id)), fauna.view().ledger.colony);
        fauna.step(&world, &mut flora);
        steps += 1;
        layers_close(&fauna, &flora, "starving");
        let Some(a) = fauna.view().animal(id).copied() else { break };
        assert!(a.body <= *bodies.last().expect("a body"), "tick {steps}: a starving colony never grows");
        if bodies.len() > s {
            assert!(a.body < bodies[bodies.len() - s], "tick {steps}: the body falls over every colony step");
        }
        bodies.push(a.body);
        let l1 = fauna.view().ledger.colony;
        let out = [0, 1, 2].map(|k| books(l1.turnover_out)[k] - books(l0.turnover_out)[k] + books(l1.excess_out)[k] - books(l0.excess_out)[k]);
        let now = stores(&a);
        for k in 0..3 {
            assert!((before[k] - now[k] - out[k]).abs() <= 1e-9 * before[k].abs().max(1e-12), "currency {k}: stores fell {} against turnover {}", before[k] - now[k], out[k]);
        }
    }
    assert!(!alive(&fauna, id), "it died ({steps} ticks)");
    assert!(bodies.last().is_some_and(|b| *b >= floor * (1.0 - 1e-9)), "alive, it was at or above its floor");
    assert_eq!(fauna.view().ledger.departed_founder(COL, Departure::Starved), 1, "departed Starved");
    let g1 = ground(&flora);
    assert_eq!(g1.2, g0.2, "no carrion");
    assert!(fauna.view().remains.iter().all(|r| r.id != id), "no dead body laid (REMAINS)");
    close(g1.0 - g0.0, s0[0], "all its organic matter in its host's litter");
    close(g1.1 - g0.1, s0[1], "all its mineral in its host's litter");
}

// ------------------------------------------------------------------ 3. the brood lag

/// **Law 3: a fed colony grows only after its brood lag** (§10.3). With turnover off, one
/// colony step over larvae raises the brood at once by `colony_yield` × the organic killed
/// (less any already matured, which is little); with the larvae then gone, half of that
/// brood has become body no sooner than a third of `brood_s` and no later than three
/// `brood_s` — the 3-stage lag of `brood_s / 3` each — and all of it in the end.
#[test]
fn a_fed_colony_grows_only_after_its_brood_lag() {
    let mut cfg = with_colony(|t| {
        // fixture: no turnover and no top-up, so the body moves only by the brood.
        t.worker_death_per_s = 0.0;
        t.sap_workers_per_m2 = 0.0;
        t.swarm_per_h = 0.0;
    });
    frozen_larvae(&mut cfg);
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let mut fauna = Fauna::new(cfg);
    let host = LarvaHost::Stand(tree.1);
    let body = larva_body(&fauna);
    larvae(&mut fauna, host, tree.0, 200.0, body);
    let t = table(&fauna);
    let id = keeper_on(&mut fauna, &world, &flora, host, t.world_found_workers, 0.0);
    let b0 = animal(&fauna, id).body;
    assert_eq!(colony::brood(&animal(&fauna, id)), 0.0, "fixture: no brood yet");
    let k0 = fauna.view().ledger.larva.eaten_colony_out.organic;
    colony_step(&mut fauna, &world, &mut flora);
    let killed = fauna.view().ledger.larva.eaten_colony_out.organic - k0;
    assert!(killed > 0.0, "it killed larvae");
    let a = animal(&fauna, id);
    let input = t.colony_yield * killed;
    close(colony::brood(&a) + (a.body - b0), input, "brood plus body gained is the yield of the kill");
    assert!(colony::brood(&a) > a.body - b0, "most of the kill is still brood after one step");
    // The larvae gone: nothing more comes in.
    let _ = fauna.lane(|cx| crate::larva::colony_take(cx, host, 1.0));
    let dt = dt_colony(&fauna);
    let mut half_at = None;
    let mut elapsed = dt;
    while elapsed < 6.0 * t.brood_s {
        colony_step(&mut fauna, &world, &mut flora);
        elapsed += dt;
        let gained = animal(&fauna, id).body - b0;
        if half_at.is_none() && gained >= 0.5 * input {
            half_at = Some(elapsed);
        }
    }
    let half = half_at.expect("the brood becomes body");
    assert!(half >= t.brood_s / 3.0, "not before a third of brood_s: {half} s");
    assert!(half <= 3.0 * t.brood_s, "within three brood_s: {half} s");
    let a = animal(&fauna, id);
    assert!(colony::brood(&a) < 0.05 * input, "in the end the brood is body: {} left of {input}", colony::brood(&a));
}

// ------------------------------------------------------------------ 4. order-free takes, territories

/// **fixture:** the reach the territory cases are laid out against, metres (16 voxels), so
/// their geometry holds whatever the tuned `forage_m`.
const REACH_M: f64 = 4.0;

/// **fixture:** the colony's flows off but the attack (no worker death, no top-up, no swarm),
/// its reach [`REACH_M`], and the larvae frozen, so a colony's stores change only by its kills.
fn territory_config() -> FaunaConfig {
    let mut cfg = with_colony(|t| {
        t.worker_death_per_s = 0.0;
        t.sap_workers_per_m2 = 0.0;
        t.swarm_per_h = 0.0;
        t.forage_m = REACH_M;
    });
    frozen_larvae(&mut cfg);
    cfg
}

/// The organic matter of every cohort on `host`.
fn host_organic(fauna: &Fauna, host: LarvaHost) -> f64 {
    fauna.view().larvae.host(host).map_or(0.0, |h| h.organic())
}

/// The share of a kill's organic matter that enters the colony's brood.
fn kill_yield(fauna: &Fauna) -> f64 {
    table(fauna).colony_yield.clamp(0.0, 1.0)
}

/// What one colony step does on two crowned vaulttrees `nests` (colonies of `w` workers,
/// introduced in `order`, so their ids and places in `animals` swap) and a third tree, the
/// shared host, 1 m from the first nest and 2 m from the second, both within reach. Larvae
/// (hatched and eggs) are on the shared host only.
struct Shared {
    /// The colonies' ids, by nest.
    ids: [u64; 2],
    /// `colony::hazards` on the shared host before the step.
    hz: Vec<(u64, f64)>,
    /// The shared host's larvae before and after the step.
    n0: f64,
    n1: f64,
    /// Its organic matter taken in the step.
    taken: f64,
    /// Each colony's stored organic matter before the step and its gain over it, by nest.
    e0: [f64; 2],
    gain: [f64; 2],
    dt: f64,
    y: f64,
}

fn shared_take(order: [usize; 2], w: [f64; 2]) -> Shared {
    let world = world(48, 64, 16);
    let mut flora = Flora::new(flora_config());
    let nests = [vaulttree(&mut flora, &world, 18, 8), vaulttree(&mut flora, &world, 30, 8)];
    let tree = vaulttree(&mut flora, &world, 22, 8);
    let mut fauna = Fauna::new(territory_config());
    let reach = table(&fauna).forage_m;
    let d = nests.map(|n| site_distance(&world, n.0, tree.0));
    assert!(d[0] < d[1] && d[1] < reach, "fixture: the shared host is nearer the first nest, and in both reaches: {d:?}");
    let shared = LarvaHost::Stand(tree.1);
    let body = larva_body(&fauna);
    larvae(&mut fauna, shared, tree.0, 120.0, body);
    eggs(&mut fauna, shared, tree.0, 60.0);
    let mut ids = [0u64; 2];
    for &k in &order {
        ids[k] = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(nests[k].1), w[k], 0.0);
    }
    let hz = colony::hazards(&fauna, &flora.view(), shared);
    let e0 = ids.map(|id| stores(&animal(&fauna, id))[0]);
    let n0 = host_count(&fauna, shared);
    let o0 = host_organic(&fauna, shared);
    let cohorts0: Vec<f64> = fauna.view().larvae.host(shared).expect("larvae").cohorts.iter().map(|c| c.count).collect();
    colony_step(&mut fauna, &world, &mut flora);
    let n1 = host_count(&fauna, shared);
    // Eggs and larvae alike: every cohort fell by one fraction.
    let cohorts1: Vec<f64> = fauna.view().larvae.host(shared).map_or_else(Vec::new, |h| h.cohorts.iter().map(|c| c.count).collect());
    assert_eq!(cohorts0.len(), cohorts1.len(), "fixture: no cohort taken whole");
    let f = 1.0 - n1 / n0;
    for (a, b) in cohorts0.iter().zip(&cohorts1) {
        close(1.0 - b / a, f, "every cohort, eggs included, loses the same fraction");
    }
    let after = ids.map(|id| stores(&animal(&fauna, id))[0]);
    Shared {
        ids,
        hz,
        n0,
        n1,
        taken: o0 - host_organic(&fauna, shared),
        e0,
        gain: [after[0] - e0[0], after[1] - e0[1]],
        dt: dt_colony(&fauna),
        y: kill_yield(&fauna),
    }
}

/// A gain of nothing, against the colony's stores (the brood's maturing moves matter between
/// a colony's stores, so its sum may move by rounding).
fn gains_nothing(gain: f64, e0: f64, what: &str) {
    assert!(gain.abs() <= 1e-9 * e0.abs().max(1e-12), "{what}: gained {gain} of {e0}");
}

/// **Law 4: colony takes are order-free, and an overlap goes to the nearer colony** (§10.4,
/// §3; territories, Wrysk 2026-10-19). Two colonies whose reaches overlap on a host take the
/// same whatever their order in `animals`; only the nearer one hunts the host, so the host
/// loses `1 − exp(−h·dt)` of every cohort (eggs too) at the owner's hazard `h` alone, the
/// owner gains the whole kill's yield, and the farther colony gains nothing. Catches: both
/// hunting it (the old stacked rule), the farther or the larger colony owning it, and the
/// owner chosen by id or by order in `animals`.
#[test]
fn colony_takes_are_order_free() {
    // fixture: the nearer colony is the smaller, and in the second order it has the higher
    // id, so neither "the strongest" nor "the lowest id" picks it.
    let w = [60.0, 140.0];
    let ab = shared_take([0, 1], w);
    let ba = shared_take([1, 0], w);
    assert!(ab.ids[0] < ab.ids[1] && ba.ids[0] > ba.ids[1], "fixture: the orders swap the ids");
    close(ab.n0, ba.n0, "fixture: the same larvae");
    assert!(ab.n1 < ab.n0, "fixture: the step takes larvae");
    close(ab.n1, ba.n1, "the same total taken whatever the order");
    close(ab.gain[0], ba.gain[0], "the nearer colony takes the same whatever the order");
    for s in [&ab, &ba] {
        assert_eq!(s.hz.len(), 1, "one colony hunts the shared host: {:?}", s.hz);
        assert_eq!(s.hz[0].0, s.ids[0], "the nearer colony hunts it: {:?} of {:?}", s.hz, s.ids);
        let h = s.hz[0].1;
        assert!(h > 0.0, "the owner hunts it: {h}");
        close(1.0 - s.n1 / s.n0, -(-h * s.dt).exp_m1(), "the host loses 1 − exp(−h·dt) at the owner's hazard");
        close(s.gain[0], s.y * s.taken, "the owner gets the whole kill's yield");
        gains_nothing(s.gain[1], s.e0[1], "the farther colony takes nothing from the shared host");
    }
}

/// A 16 m ring with four crowned vaulttrees on one row: nest A at `x = 16`, nest B at
/// `x = 24` (2 m apart, each in the other's reach), a host H at `x = 30` (3.5 m from A, 1.5 m
/// from B) and a far host F at `x = 50` (beyond both reaches, wrapped). Colonies of 140
/// workers on A (introduced first: the lower id) and 60 on B (fixture: so neither the larger
/// nor the lower-id colony is H's nearer one). No larvae yet. Trees: `[A, B, H, F]`.
fn territory_world() -> (World, Flora, Fauna, [u64; 2], [(Site, u64); 4]) {
    let world = world(64, 64, 16);
    let mut flora = Flora::new(flora_config());
    let trees = [16, 24, 30, 50].map(|x| vaulttree(&mut flora, &world, x, 8));
    let mut fauna = Fauna::new(territory_config());
    let reach = table(&fauna).forage_m;
    let d = |i: usize, j: usize| site_distance(&world, trees[i].0, trees[j].0);
    assert!(d(0, 1) < reach && d(0, 2) < reach, "fixture: A reaches B's home and H");
    assert!(d(1, 2) < d(0, 2), "fixture: H is nearer B");
    assert!(d(3, 0) > reach && d(3, 1) > reach, "fixture: F is beyond every reach");
    let a = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(trees[0].1), 140.0, 0.0);
    let b = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(trees[1].1), 60.0, 0.0);
    assert!(a < b, "fixture: A has the lower id");
    (world, flora, fauna, [a, b], trees)
}

/// **Territories: every host has at most one hunter, the right one, at the unchanged hazard**
/// (Wrysk 2026-10-19). In [`territory_world`] with larvae and eggs on every tree: each home is
/// hunted by its own colony alone though it lies in the other's reach; H, in both reaches, by
/// B (the nearer) alone; F, beyond both, by none. B's hazard on H is `vine_efficiency` of its
/// hazard on its home (one Holling denominator, `eff` 1 at home). Over one step each host
/// loses `1 − exp(−h·dt)` at its one hunter's hazard and F loses nothing; A gains the yield of
/// its home's kill only, B of its home's and H's; both layers' books close.
#[test]
fn each_host_is_hunted_by_its_nearest_colony_alone() {
    let (world, mut flora, mut fauna, [a, b], trees) = territory_world();
    let hosts = trees.map(|t| LarvaHost::Stand(t.1));
    let body = larva_body(&fauna);
    for (k, t) in trees.iter().enumerate() {
        larvae(&mut fauna, hosts[k], t.0, 80.0 + 20.0 * k as f64, body);
        eggs(&mut fauna, hosts[k], t.0, 40.0);
    }
    let hz: Vec<Vec<(u64, f64)>> = hosts.iter().map(|&h| colony::hazards(&fauna, &flora.view(), h)).collect();
    let only = |k: usize, id: u64, what: &str| -> f64 {
        assert_eq!(hz[k].len(), 1, "{what}: one hunter: {:?}", hz[k]);
        assert_eq!(hz[k][0].0, id, "{what}: {:?} (A {a}, B {b})", hz[k]);
        assert!(hz[k][0].1 > 0.0, "{what}: a positive hazard: {:?}", hz[k]);
        hz[k][0].1
    };
    let h = [only(0, a, "A's home is A's"), only(1, b, "B's home is B's"), only(2, b, "H goes to the nearer B")];
    assert!(hz[3].is_empty(), "F, beyond every reach, has no hunter: {:?}", hz[3]);
    let eff = table(&fauna).vine_efficiency;
    assert!(eff > 0.0, "fixture: a colony hunts off its home");
    close(h[2] / h[1], eff, "an owned host off the home is hunted at vine_efficiency of the home's rate");

    let n0 = hosts.map(|k| host_count(&fauna, k));
    let o0 = hosts.map(|k| host_organic(&fauna, k));
    let e0 = [a, b].map(|id| stores(&animal(&fauna, id))[0]);
    colony_step(&mut fauna, &world, &mut flora);
    let dt = dt_colony(&fauna);
    for k in 0..3 {
        close(1.0 - host_count(&fauna, hosts[k]) / n0[k], -(-h[k] * dt).exp_m1(), "each host loses 1 − exp(−h·dt) at its one hunter's hazard");
    }
    assert_eq!(host_count(&fauna, hosts[3]), n0[3], "F loses nothing");
    let taken = [0, 1, 2].map(|k| o0[k] - host_organic(&fauna, hosts[k]));
    let y = kill_yield(&fauna);
    let gain = [a, b].map(|id| stores(&animal(&fauna, id))[0]);
    close(gain[0] - e0[0], y * taken[0], "A gains its home's kill only");
    close(gain[1] - e0[1], y * (taken[1] + taken[2]), "B gains its home's kill and H's");
    layers_close(&fauna, &flora, "a step with neighbouring colonies");
}

/// **A neighbour's ground does not dilute a colony's search** (territories). In
/// [`territory_world`], larvae added to H (B's) leave A's hazard on its home unchanged, though
/// H lies in A's reach, while B's hazard on its home falls (H's larvae join B's handling
/// load). Catches a territory that gates the take but still counts every host in reach in the
/// Holling denominator.
#[test]
fn a_neighbours_ground_does_not_dilute_a_colonys_search() {
    let (_world, flora, mut fauna, [a, b], trees) = territory_world();
    let hosts = trees.map(|t| LarvaHost::Stand(t.1));
    let body = larva_body(&fauna);
    larvae(&mut fauna, hosts[0], trees[0].0, 100.0, body);
    larvae(&mut fauna, hosts[1], trees[1].0, 100.0, body);
    let rate = |fauna: &Fauna, k: usize, id: u64| {
        colony::hazards(fauna, &flora.view(), hosts[k]).iter().find(|(c, _)| *c == id).map(|(_, h)| *h).expect("the home's colony hunts it")
    };
    let before = (rate(&fauna, 0, a), rate(&fauna, 1, b));
    // fixture: many larvae, so B's handling load moves its rate well past rounding.
    larvae(&mut fauna, hosts[2], trees[2].0, 2000.0, body);
    let after = (rate(&fauna, 0, a), rate(&fauna, 1, b));
    close(after.0, before.0, "A's rate on its home ignores larvae on B's ground");
    assert!(after.1 < before.1, "fixture: H's larvae load its owner B: {} → {}", before.1, after.1);
}

/// **A host equidistant from two nests has one hunter: the lower colony id** (territories,
/// ties to the lower id). Nests at `x = 16` and `x = 28`, the host at `x = 22` (1.5 m from
/// each); in either introduction order (which swaps the ids) the host has exactly one hunter,
/// the colony with the lower id, and loses `1 − exp(−h·dt)` at its hazard alone. Catches a
/// tie that both colonies hunt, or none.
#[test]
fn an_equidistant_host_goes_to_the_lower_colony_id() {
    for order in [[0usize, 1], [1, 0]] {
        let world = world(48, 64, 16);
        let mut flora = Flora::new(flora_config());
        let nests = [vaulttree(&mut flora, &world, 16, 8), vaulttree(&mut flora, &world, 28, 8)];
        let tree = vaulttree(&mut flora, &world, 22, 8);
        let mut fauna = Fauna::new(territory_config());
        let d = nests.map(|n| site_distance(&world, n.0, tree.0));
        assert!(d[0] == d[1] && d[0] < table(&fauna).forage_m, "fixture: equidistant and in reach: {d:?}");
        let host = LarvaHost::Stand(tree.1);
        let body = larva_body(&fauna);
        larvae(&mut fauna, host, tree.0, 120.0, body);
        let mut ids = [0u64; 2];
        for &k in &order {
            ids[k] = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(nests[k].1), 100.0, 0.0);
        }
        let hz = colony::hazards(&fauna, &flora.view(), host);
        assert_eq!(hz.len(), 1, "order {order:?}: one hunter on a tie: {hz:?}");
        assert_eq!(hz[0].0, ids[0].min(ids[1]), "order {order:?}: the lower id: {hz:?} of {ids:?}");
        let n0 = host_count(&fauna, host);
        colony_step(&mut fauna, &world, &mut flora);
        close(1.0 - host_count(&fauna, host) / n0, -(-hz[0].1 * dt_colony(&fauna)).exp_m1(), "taken at the one hunter's hazard");
    }
}

/// **A colony that dies for host loss owns nothing: the next-nearest colony in reach takes its
/// ground in that step** (territories, `lost`). Nest X at `x = 18` (too small to abscond),
/// nest Y at `x = 30`, a host H at `x = 22` nearer X, larvae on H only. With X's tree standing
/// X owns H and Y gains nothing; with X's tree cleared, X dies for its host in the step and Y
/// hunts H in that same step, gaining the yield of all H loses. Catches a dying colony's
/// territory left unhunted (or still hunted by it).
#[test]
fn a_colony_lost_with_its_host_passes_its_ground_to_the_next_nearest() {
    let arm = |clear: bool| {
        let world = world(48, 64, 16);
        let mut flora = Flora::new(flora_config());
        let x = vaulttree(&mut flora, &world, 18, 8);
        let y = vaulttree(&mut flora, &world, 30, 8);
        let tree = vaulttree(&mut flora, &world, 22, 8);
        let mut fauna = Fauna::new(territory_config());
        let t = table(&fauna);
        let (dx, dy) = (site_distance(&world, x.0, tree.0), site_distance(&world, y.0, tree.0));
        assert!(dx < dy && dy < t.forage_m, "fixture: H is nearer X, in both reaches: {dx} {dy}");
        let host = LarvaHost::Stand(tree.1);
        let body = larva_body(&fauna);
        larvae(&mut fauna, host, tree.0, 120.0, body);
        // fixture: X under found_workers (it dies with its host), above its floor.
        let wx = 0.5 * (t.min_workers + t.found_workers);
        let xid = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(x.1), wx, 0.0);
        let yid = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(y.1), 100.0, 0.0);
        let hz = colony::hazards(&fauna, &flora.view(), host);
        assert_eq!(hz.iter().map(|(c, _)| *c).collect::<Vec<_>>(), vec![xid], "fixture: X owns H while it lives");
        if clear {
            assert!(flora.apply(&world, FloraCommand::Clear { x: 18, z: 8 }), "fixture: X's tree is cleared");
        }
        let e0 = stores(&animal(&fauna, yid))[0];
        let o0 = host_organic(&fauna, host);
        colony_step(&mut fauna, &world, &mut flora);
        let gain = stores(&animal(&fauna, yid))[0] - e0;
        (gain, e0, o0 - host_organic(&fauna, host), kill_yield(&fauna), fauna.view().ledger.colony.died_host_lost)
    };
    let (gain, e0, taken, _, lost) = arm(false);
    assert_eq!(lost, 0, "fixture: X's host stands");
    assert!(taken > 0.0, "X hunts H");
    gains_nothing(gain, e0, "Y gains nothing from X's ground");
    let (gain, _, taken, y, lost) = arm(true);
    assert_eq!(lost, 1, "fixture: X dies with its host");
    assert!(taken > 0.0, "H is still hunted in the step X dies");
    close(gain, y * taken, "Y takes over H and gains its whole kill");
}

/// The key of a Host place row at `site`, as the colony's samples write it.
fn host_key(site: Site) -> u64 {
    crate::subjects::subject_key(intent::Subject::Place {
        kind: PlaceKind::Host,
        x: (f64::from(site.x) + 0.5) * V,
        z: (f64::from(site.z) + 0.5) * V,
        y_m: 0.0,
        seen_tick: 0,
    })
}

/// **A colony's Host slots are exactly the ground it hunts** (territories, COLONY C5): in
/// [`territory_world`] with larvae on every tree, each colony's valid Host rows hold the
/// hosts `colony::hazards` lists it on, and no other: A's its home only (not B's home nor H,
/// both in its reach), B's its home and H (not A's home, in its reach, nor F). So a forage
/// focus subject, a row of these, always lies on ground the colony hunts.
#[test]
fn a_colonys_host_slots_are_exactly_the_ground_it_hunts() {
    let (world, mut flora, mut fauna, ids, trees) = territory_world();
    let hosts = trees.map(|t| LarvaHost::Stand(t.1));
    let body = larva_body(&fauna);
    for (k, t) in trees.iter().enumerate() {
        larvae(&mut fauna, hosts[k], t.0, 100.0, body);
    }
    let hunted: Vec<Vec<u64>> = ids
        .iter()
        .map(|&id| {
            let mut keys: Vec<u64> = (0..4)
                .filter(|&k| colony::hazards(&fauna, &flora.view(), hosts[k]).iter().any(|(c, _)| *c == id))
                .map(|k| host_key(trees[k].0))
                .collect();
            keys.sort_unstable();
            keys
        })
        .collect();
    assert_eq!(hunted[0], vec![host_key(trees[0].0)], "fixture: A hunts its home alone");
    let mut b_ground = vec![host_key(trees[1].0), host_key(trees[2].0)];
    b_ground.sort_unstable();
    assert_eq!(hunted[1], b_ground, "fixture: B hunts its home and H");
    let holds = ids.map(|id| {
        let h = Hold::new("forage", None, BodyActions::default());
        hold(&mut fauna, id, &h);
        h
    });
    for _ in 0..24 {
        if holds.iter().all(|h| !h.seen.lock().unwrap().is_empty()) {
            break;
        }
        colony_step(&mut fauna, &world, &mut flora);
    }
    for (c, h) in holds.iter().enumerate() {
        let seen = h.seen.lock().unwrap();
        let s = seen.first().expect("fixture: each colony samples within 24 steps");
        let mut slotted: Vec<u64> = (0..s.valid.len()).filter(|&r| s.valid[r] > 0.0).map(|r| s.keys[r]).collect();
        slotted.sort_unstable();
        assert_eq!(slotted, hunted[c], "colony {}: its Host slots are its territory", ids[c]);
    }
}

/// **`colony_take` takes eggs and larvae pro rata** (plan §12.8): `fraction` of every cohort
/// on the host, booked `eaten_colony` and `eaten_colony_out` in the field's books, which
/// close.
#[test]
fn colony_take_takes_every_cohort_pro_rata_and_books_it() {
    let mut cfg = crate::larva::insect_config();
    frozen_larvae(&mut cfg);
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let mut fauna = Fauna::new(cfg);
    let host = LarvaHost::Stand(tree.1);
    let body = larva_body(&fauna);
    larvae(&mut fauna, host, tree.0, 30.0, body);
    eggs(&mut fauna, host, tree.0, 50.0);
    let before: Vec<Cohort> = fauna.view().larvae.host(host).expect("larvae").cohorts.clone();
    let field0 = fauna.view().larvae.organic();
    let l0 = fauna.view().ledger.larva;
    let fraction = 0.3; // fixture
    let got = fauna.lane(|cx| crate::larva::colony_take(cx, host, fraction)).expect("a take");
    let after = fauna.view().larvae.host(host).expect("larvae").cohorts.clone();
    for (b, a) in before.iter().zip(&after) {
        close(a.count, (1.0 - fraction) * b.count, "count");
        close(a.organic, (1.0 - fraction) * b.organic, "organic");
        close(a.mineral, (1.0 - fraction) * b.mineral, "mineral");
        close(a.energy, (1.0 - fraction) * b.energy, "energy");
    }
    let l1 = fauna.view().ledger.larva;
    close(l1.eaten_colony - l0.eaten_colony, fraction * before.iter().map(|c| c.count).sum::<f64>(), "booked count");
    close(l1.eaten_colony_out.organic - l0.eaten_colony_out.organic, got.organic, "booked organic");
    close(field0 - fauna.view().larvae.organic(), got.organic, "the field gave what was taken");
}

// ------------------------------------------------------------------ 5. defence through the world

/// The loftstrider rebuilt at the common mass so one stand feeds it, as `ls_browse_tests` does.
fn ls_config(mut c: FaunaConfig, senses: bool) -> FaunaConfig {
    let k = crate::COMMON_MASS_SCALE / c.founders[LS.index()].mass_scale;
    c.founders[LS.index()].scale_mass(k);
    c.founders[LS.index()].senses.live = senses;
    for p in &mut c.founders {
        p.active = Activity::Always;
    }
    c
}

/// A hungry loftstrider at `(16, 8)` facing the tree at `(20, 8)`, its eating latch on.
fn hungry_ls(fauna: &mut Fauna, world: &World) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounder { x: 16, z: 8, founder: LS, stores: StartingStores { body: 1.0, reserve: 0.0 }, heading_rad: EAST }));
    let id = fauna.animals().last().expect("introduced").id;
    fauna.body_mut(id).eating = true;
    id
}

fn ls_eaten(fauna: &Fauna) -> f64 {
    fauna.view().ledger.eaten_by_founder_food[LS.index()][crate::Food::Foliage.index()]
}

/// A tree world for law 5: the tree (stripped under `deter_below` when `stripped`), a held
/// feeding loftstrider, and (when `guarded`) a colony on the tree, inert but for defence.
fn browse_arm(guarded: bool, stripped: bool, colony: impl Fn(&mut Fauna, u64)) -> (World, Flora, Fauna, u64, Option<u64>) {
    let mut cfg = ls_config(with_colony(|t| {
        let deter = t.deter;
        inert(t);
        t.deter = deter;
    }), false);
    prompt(&mut cfg);
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let host = LarvaHost::Stand(tree.1);
    let mut fauna = Fauna::new(cfg);
    if stripped {
        strip_below(&mut flora, tree.0, host, 0.8 * table(&fauna).deter_below);
    }
    let ls = hungry_ls(&mut fauna, &world);
    assert!(fauna.set_controller(ls, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]))));
    let c = guarded.then(|| {
        let t = table(&fauna);
        let id = colony_on(&mut fauna, &world, &flora, host, t.world_found_workers, 0.0);
        colony(&mut fauna, id);
        id
    });
    (world, flora, fauna, ls, c)
}

/// Step two arms in lockstep, the loftstrider's bite each tick: `(tick, bite_a, bite_b)` for
/// every tick, until `done` or `limit`.
fn lockstep(a: &mut (World, Flora, Fauna, u64, Option<u64>), b: &mut (World, Flora, Fauna, u64, Option<u64>), limit: usize, mut done: impl FnMut(&Fauna, &Fauna) -> bool) -> Vec<(u64, f64, f64)> {
    let mut out = Vec::new();
    for _ in 0..limit {
        let (ea, eb) = (ls_eaten(&a.2), ls_eaten(&b.2));
        for arm in [&mut *a, &mut *b] {
            if let Some(mut x) = arm.2.try_body_mut(arm.3) {
                x.eating = true;
            }
            arm.2.step(&arm.0, &mut arm.1);
        }
        out.push((a.2.tick, ls_eaten(&a.2) - ea, ls_eaten(&b.2) - eb));
        if done(&a.2, &b.2) {
            break;
        }
    }
    out
}

/// **Law 5: a stripped, defended tree gives smaller foliage bites; an unstripped one does
/// not** (§10.5, §6). Lockstep twins, a held feeding loftstrider at the tree:
///
/// - at a full crown, a colony under its heuristic never defends, and every bite equals the
///   unguarded twin's;
/// - at a crown stripped under `deter_below`, the heuristic defends once bitten (its record's
///   proposal is `defend`), and from the first bite that differs the guarded twin's is smaller —
///   by exactly `(1 − deter)` while a brain holds defend from the start;
/// - under its own heuristic, a loftstrider at a stripped, defended tree gives the stay up
///   sooner than at the unguarded one.
#[test]
fn a_stripped_defended_tree_gives_smaller_foliage_bites_and_an_unstripped_one_does_not() {
    let teachers = crate::larva::insect_config().teachers;
    let keeper = |f: &mut Fauna, id: u64| assert!(f.set_controller(id, crate::heuristic(COL, teachers)));
    let ticks = 6 * colony::stride_ticks(&crate::larva::insect_config()) as usize;

    // Full crown: the heuristic never defends and the bites are the unguarded twin's.
    let mut open = browse_arm(false, false, |_, _| {});
    let mut guarded = browse_arm(true, false, keeper);
    let full = (guarded.4).expect("a colony");
    let bites = lockstep(&mut open, &mut guarded, ticks, |_, _| false);
    assert!(bites.iter().any(|b| b.1 > 0.0), "fixture: it bites");
    for (t, x, y) in &bites {
        assert_eq!(x.to_bits(), y.to_bits(), "tick {t}: a full guarded crown bites as an unguarded one");
    }
    assert!(!colony::defending(&animal(&guarded.2, full)), "no defence above deter_below");
    assert_eq!(guarded.2.view().ledger.colony.bites_deterred, 0);

    // Stripped crown, the heuristic: it defends once bitten, and the bites shrink.
    let mut open = browse_arm(false, true, |_, _| {});
    let mut guarded = browse_arm(true, true, keeper);
    let c = guarded.4.expect("a colony");
    let defend = menu_of(COL).index("defend").expect("defend");
    let bites = lockstep(&mut open, &mut guarded, 40 * ticks, |_, g| g.view().ledger.colony.bites_deterred > 0);
    let a = animal(&guarded.2, c);
    assert!(colony::defending(&a), "the heuristic defends a stripped, bitten crown");
    assert_eq!(usize::from(a.intent.proposal), defend, "its record proposes defend");
    let first = bites.iter().find(|b| b.1.to_bits() != b.2.to_bits()).expect("the bites part once it defends");
    assert!(first.2 < first.1, "the defended crown's bite is smaller: {} against {}", first.2, first.1);

    // A brain holding defend from the first sample: the first differing bite is (1 − deter).
    let h = Hold::new("defend", None, BodyActions { defend: 1.0, ..BodyActions::default() });
    let mut held = browse_arm(true, true, |f, id| hold(f, id, &h));
    let mut quiet = browse_arm(true, true, |f, id| hold(f, id, &Hold::new("forage", None, BodyActions::default())));
    let deter = table(&held.2).deter;
    assert!(deter > 0.0 && deter < 1.0, "fixture: deterrence shrinks a bite and leaves some");
    let bites = lockstep(&mut quiet, &mut held, 4 * ticks, |_, _| false);
    let first = bites.iter().find(|b| b.1.to_bits() != b.2.to_bits()).expect("the bites part once it defends");
    close(first.2, (1.0 - deter) * first.1, "the defended bite is (1 − deter) of the undefended one");

    // The stay: a loftstrider on its own heuristic gives up a defended, stripped tree sooner
    // than the same tree undefended. Each arm runs until its first stay at the tree ends
    // (`forage_tally().stays`), however it ends: the tick, and whether it was a give-up.
    //
    // **fixture: the memory weight.** It gives a stand up when the stand's offer falls under
    // `give_up_vs_memory` × its remembered intake (LS-ROAM). That memory starts at its first
    // bites here and lags a falling offer, and the fixture steps no flora, so at the default
    // weight of 1 every bite of an undefended crown offers a hair under the memory: both stays
    // end at the first allowed sample (`give_up_min_s`) and the clause compares nothing. The
    // fixture weight sits halfway between a deterred bite's share `(1 − deter)` and 1: an
    // undefended crown is held until stripping takes its offer that far under the memory (or
    // the heuristic moves on), and a deterred bite drops the offer under it at once. Both arms
    // share the weight; the colony's defence is all that differs.
    let stay = |guarded: bool| {
        let mut cfg = ls_config(with_colony(|t| {
            let deter = t.deter;
            inert(t);
            t.deter = deter;
        }), true);
        prompt(&mut cfg);
        cfg.teachers.give_up_window_s = 0.0;
        let deter = cfg.colony.deter;
        assert!(deter > 0.0 && deter < 1.0, "fixture: deterrence shrinks a bite and leaves some");
        cfg.founders[LS.index()].give_up_vs_memory = 1.0 - 0.5 * deter;
        let world = world(40, 64, 16);
        let mut flora = Flora::new(flora_config());
        let tree = vaulttree(&mut flora, &world, 20, 8);
        let host = LarvaHost::Stand(tree.1);
        let mut fauna = Fauna::new(cfg.clone());
        strip_below(&mut flora, tree.0, host, 0.8 * table(&fauna).deter_below);
        let ls = hungry_ls(&mut fauna, &world);
        assert!(fauna.set_controller(ls, crate::heuristic(LS, cfg.teachers)));
        if guarded {
            let t = table(&fauna);
            let c = colony_on(&mut fauna, &world, &flora, host, t.world_found_workers, 0.0);
            keeper(&mut fauna, c);
        }
        let mut on_patch_s = 0.0;
        for t in 0..200_000u64 {
            if let Some(mut x) = fauna.try_body_mut(ls) {
                x.eating = true;
            }
            fauna.step(&world, &mut flora);
            let tally = fauna.forage_tally()[LS.index()];
            if tally.stays > 0 {
                return Some((t, on_patch_s, tally.give_ups > 0));
            }
            if let Some(&(_, s, _)) = fauna.forage_stays().iter().find(|s| s.0 == ls) {
                on_patch_s = s;
            }
        }
        None
    };
    let (defended, _, gave_up) = stay(true).expect("its stay at the defended tree ends");
    assert!(gave_up, "it gives the defended tree up (tick {defended})");
    match stay(false) {
        Some((open, open_s, _)) => {
            // A stay the rule ends at once ends at the first sample past the least stay.
            let teachers = crate::larva::insect_config().teachers;
            let least = teachers.give_up_min_s + LS.manifest().cadence_ticks() as f64 * cubarium_voxel::DT;
            assert!(open_s > least, "fixture: the undefended stay ({open_s} s) outlasts the least stay, so the clause is not bound by it");
            assert!(defended < open, "it leaves the defended tree sooner: {defended} against {open} ticks");
        }
        None => {} // still at the undefended tree when the run ends: longer still
    }
}

// ------------------------------------------------------------------ 6. seedporters

/// **Law 6: a seedporter is never deterred** (§10.6, §6). A hungry seedporter perched in a
/// vaulttree's crown (nuts on, larvae there), on its own heuristic, beside a crown stripped
/// under `deter_below` that a colony defends (a brain holding defend; attack off so the
/// larvae are the same): its every state — bites of fruit, nut and larva, its roost and its
/// stay — equals its twin's at the same tree unguarded, tick for tick.
#[test]
fn a_seedporter_is_never_deterred() {
    let arm = |guarded: bool| {
        let mut cfg = with_colony(|t| {
            let deter = t.deter;
            inert(t);
            t.deter = deter;
        });
        frozen_larvae(&mut cfg);
        for p in &mut cfg.founders {
            p.active = Activity::Always;
        }
        let world = world(40, 64, 16);
        let mut flora = Flora::new(FloraConfig::default());
        let tree = vaulttree(&mut flora, &world, 20, 8);
        let host = LarvaHost::Stand(tree.1);
        let mut fauna = Fauna::new(cfg);
        fauna.set_births_enabled(false);
        strip_below(&mut flora, tree.0, host, 0.8 * table(&fauna).deter_below);
        let body = larva_body(&fauna);
        larvae(&mut fauna, host, tree.0, 30.0, body);
        let top = flora.view().layers_at(tree.0).filter(|l| l.foliage_index.is_some()).map(|l| l.cell).max().expect("a crown");
        let (x, z) = ((f64::from(tree.0.x) + 0.5) * V, (f64::from(tree.0.z) + 0.5) * V);
        assert!(fauna.apply(&world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: EAST, y_m: (top + 1) as f64 * V }, founder: SP, stores: StartingStores { body: 1.0, reserve: 0.3 } }));
        let sp = fauna.animals().last().expect("introduced").id;
        let teachers = fauna.config().teachers;
        assert!(fauna.set_controller(sp, crate::heuristic(SP, teachers)));
        let c = guarded.then(|| {
            let t = table(&fauna);
            let id = colony_on(&mut fauna, &world, &flora, host, t.world_found_workers, 0.0);
            hold(&mut fauna, id, &Hold::new("defend", None, BodyActions { defend: 1.0, ..BodyActions::default() }));
            id
        });
        (world, flora, fauna, sp, c)
    };
    let (wa, mut fa, mut a, sp_a, _) = arm(false);
    let (wb, mut fb, mut b, sp_b, c) = arm(true);
    assert_eq!(sp_a, sp_b, "fixture: the seedporter is introduced first");
    let c = c.expect("a colony");
    let n = 8 * colony::stride_ticks(a.config()) as usize;
    let mut defended = false;
    for t in 0..n {
        a.step(&wa, &mut fa);
        b.step(&wb, &mut fb);
        defended |= colony::defending(&animal(&b, c));
        assert_eq!(a.view().animal(sp_a), b.view().animal(sp_b), "tick {t}: the seedporter is the same body at a defended tree");
        let food = |f: &Fauna| f.view().ledger.bites_by_founder_food[SP.index()];
        assert_eq!(food(&a), food(&b), "tick {t}: its bites by food");
    }
    assert!(defended, "fixture: the colony defended");
    assert!(a.view().ledger.bites_by_founder[SP.index()] > 0, "fixture: it ate");
    assert_eq!(a.check_tally(), b.check_tally(), "its tree checks");
}

// ------------------------------------------------------------------ 7. the guard harness

/// **The twin world** of laws 7 and the guards: a vaulttree and a vine, larvae on both
/// (frozen), and one body of every other lineage on its own heuristic — a seedporter perched
/// in the tree's crown, a loftstrider at the tree, a bellwing over it, walkers round it —
/// every lineage awake, births off. With `colonies`, colonies on both hosts (inert, so their
/// presence is all that differs), introduced after the others so every other id is the same.
fn twin(colonies: bool) -> (World, Flora, Fauna, Vec<u64>, Vec<u64>) {
    let mut cfg = with_colony(inert);
    frozen_larvae(&mut cfg);
    for p in &mut cfg.founders {
        p.active = Activity::Always;
    }
    let world = world(48, 64, 16);
    let mut flora = Flora::new(FloraConfig::default());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let (vine, _) = vine_patch(&mut flora, &world, 4, 2, 6);
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    let body = larva_body(&fauna);
    larvae(&mut fauna, LarvaHost::Stand(tree.1), tree.0, 40.0, body);
    larvae(&mut fauna, LarvaHost::Vine(vine), vine_root(&flora, vine), 20.0, body);
    let mut others = Vec::new();
    let full = StartingStores { body: 1.0, reserve: 0.4 };
    let teachers = fauna.config().teachers;
    let ground: [(Founder, i64, u32); 8] = [
        (LS, 16, 8),
        (Founder::Browser, 26, 6),
        (Founder::Blind, 12, 10),
        (Founder::Capgnawer, 30, 12),
        (Founder::RippleSnail, 34, 4),
        (Founder::Lanternjaw, 24, 10),
        (Founder::Chorister, 40, 8),
        (SP, 22, 4),
    ];
    for (f, x, z) in ground {
        if fauna.apply(&world, Command::IntroduceFounder { x, z, founder: f, stores: full, heading_rad: EAST }) {
            others.push(fauna.animals().last().expect("introduced").id);
        }
    }
    let top = flora.view().layers_at(tree.0).filter(|l| l.foliage_index.is_some()).map(|l| l.cell).max().expect("a crown");
    let (x, z) = ((f64::from(tree.0.x) + 0.5) * V, (f64::from(tree.0.z) + 0.5) * V);
    assert!(fauna.apply(&world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: EAST, y_m: (top + 1) as f64 * V }, founder: SP, stores: full }), "fixture: a seedporter in the crown");
    others.push(fauna.animals().last().expect("introduced").id);
    if fauna.apply(&world, Command::IntroduceAloft { pose: Pose { x: x - 1.0, z, heading_rad: EAST, y_m: 2.0 }, founder: BW, stores: full }) {
        others.push(fauna.animals().last().expect("introduced").id);
    }
    assert!(others.len() >= 8, "fixture: most lineages placed: {}", others.len());
    for &id in &others {
        let f = animal(&fauna, id).founder.expect("a lineage");
        assert!(fauna.set_controller(id, crate::heuristic(f, teachers)));
    }
    let mut cols = Vec::new();
    if colonies {
        let t = table(&fauna);
        cols.push(keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(tree.1), t.world_found_workers, 0.0));
        cols.push(keeper_on(&mut fauna, &world, &flora, LarvaHost::Vine(vine), t.world_found_workers, 0.0));
    }
    (world, flora, fauna, others, cols)
}

/// **Law 7: every other lineage's observation is identical with and without colonies**
/// (§10.7; the guard against a missed `anchored` check). Over several colony samples, every
/// other body's observation at every controller sample is byte-identical in the twin worlds,
/// as are its two action labels, and every other body is the same body (pose, stores, intent
/// record, everything) after every tick; the larva field and the flora are the same.
#[test]
fn others_observations_are_identical_with_and_without_colonies() {
    let (wa, mut fa, mut a, others, _) = twin(false);
    let (wb, mut fb, mut b, others_b, cols) = twin(true);
    assert_eq!(others, others_b, "fixture: the same ids");
    assert_eq!(cols.len(), 2, "fixture: two colonies");
    a.start_tap();
    b.start_tap();
    let n = 3 * stride(&a) as usize + 50;
    for t in 0..n {
        a.step(&wa, &mut fa);
        b.step(&wb, &mut fb);
        for &id in &others {
            assert_eq!(a.view().animal(id), b.view().animal(id), "tick {t}: body {id} differs with colonies present");
        }
        assert_eq!(a.view().larvae, b.view().larvae, "tick {t}: the larva field");
    }
    let (ta, tb) = (a.take_tap().expect("the tap"), b.take_tap().expect("the tap"));
    let mut sampled = 0;
    for &id in &others {
        let (sa, sb) = (ta.stream(id).unwrap_or(&[]), tb.stream(id).unwrap_or(&[]));
        assert_eq!(sa.len(), sb.len(), "body {id}: the same samples");
        for (x, y) in sa.iter().zip(sb) {
            assert_eq!(x.tick, y.tick);
            let bits = |o: &[f64]| o.iter().map(|v| v.to_bits()).collect::<Vec<u64>>();
            assert_eq!(bits(&x.observation), bits(&y.observation), "body {id} at tick {}: its observation", x.tick);
            assert_eq!(x.own, y.own, "body {id}: its own label");
            assert_eq!(x.executed, y.executed, "body {id}: its executed label");
            sampled += 1;
        }
    }
    assert!(sampled > others.len(), "fixture: every body was sampled: {sampled}");
    assert_eq!(fa.view().organic().to_bits(), fb.view().organic().to_bits(), "the flora's matter");
    assert_eq!(fa.view().ledger, fb.view().ledger, "the flora's books");
}

/// **No other body perceives, smells or collides with a colony** (plan §2's guards). In the
/// colony twin, at every tick no other body's percept holds a colony (tracks, per-class best,
/// focus); the scent field in every channel and every body's tremor reading equal the
/// colony-free twin's; and the seedporter perched in the colony's crown and the loftstrider
/// browsing it stand exactly where their twins stand.
#[test]
fn no_other_body_perceives_smells_or_collides_with_a_colony() {
    let (wa, mut fa, mut a, others, _) = twin(false);
    let (wb, mut fb, mut b, _, cols) = twin(true);
    let n = 3 * stride(&a) as usize;
    let c = wb.config().clone();
    for t in 0..n {
        a.step(&wa, &mut fa);
        b.step(&wb, &mut fb);
        for &id in &others {
            if let Some(p) = b.percept(id) {
                let held = p.tracks.iter().chain(p.best.iter()).chain(std::iter::once(&p.focus));
                for tr in held.filter(|tr| tr.known) {
                    assert!(!cols.contains(&tr.id), "tick {t}: body {id} perceives colony {}", tr.id);
                }
            }
            assert_eq!(a.view().tremor(&wa.view(), id), b.view().tremor(&wb.view(), id), "tick {t}: body {id}'s tremor");
            let (pa, pb) = (a.view().animal(id).map(|x| x.pose), b.view().animal(id).map(|x| x.pose));
            assert_eq!(pa, pb, "tick {t}: body {id} stands where its twin stands");
        }
        if t % 20 == 0 {
            for ch in crate::ScentChannel::ALL {
                for x in 0..c.width {
                    for z in 0..c.depth {
                        let site = Site { x, y: 2, z };
                        let (sa, sb) = (a.scent_level(&wa.view(), ch, site), b.scent_level(&wb.view(), ch, site));
                        assert_eq!(sa.to_bits(), sb.to_bits(), "tick {t}: {ch:?} scent at {site:?}");
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ 8. riders

/// **Law 8: no lanternjaw rider takes a colony as host** (§10.8, §6). With a colony the only
/// non-lanternjaw body in the world, the rider's one host rule (`bearing_host`, which both a
/// hatching egg and an outgrown rider use) finds no host anywhere near it, at any radius; with
/// a frondgrazer beside it, the host is the frondgrazer.
#[test]
fn no_lanternjaw_rider_takes_a_colony_as_host() {
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let mut fauna = Fauna::new(crate::larva::insect_config());
    let t = table(&fauna);
    let c = colony_on(&mut fauna, &world, &flora, LarvaHost::Stand(tree.1), t.world_found_workers, 0.0);
    let at = animal(&fauna, c).pose;
    let rider = fauna.config().founder(Founder::Lanternjaw).core.body_min;
    for radius in [1.0, 10.0, 1.0e6] {
        let host = super::bearing_host(&fauna, &[], Founder::Lanternjaw, rider, (at.x, at.z), radius, world.config().wrap_m());
        assert!(host.is_none(), "radius {radius}: a colony is no host: {host:?}");
    }
    assert!(fauna.apply(&world, Command::IntroduceFounder { x: 21, z: 8, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: EAST }));
    let grazer = fauna.animals().last().expect("introduced").id;
    let host = super::bearing_host(&fauna, &[], Founder::Lanternjaw, rider, (at.x, at.z), 1.0e6, world.config().wrap_m()).expect("the frondgrazer bears it");
    assert_eq!(host.id, grazer, "the host is the frondgrazer, never the nearer colony");
}

// ------------------------------------------------------------------ 9. never moves

/// **Law 9 (the fauna half) and the anchor guard: an anchored body never moves off its
/// anchor** (§10.9). In the busy twin world over many colony samples, each colony's pose and
/// site never change, its anchor holds its host, its pose stands at the host (a vaulttree's
/// column centre, inside its crown band; the vine's root site).
#[test]
fn an_anchored_body_never_moves() {
    let (world, mut flora, mut fauna, _, cols) = twin(true);
    let start: Vec<Animal> = cols.iter().map(|&id| animal(&fauna, id)).collect();
    for a in &start {
        assert!(crate::anchored(a), "a colony is anchored");
        match a.anchor.expect("an anchor").host {
            LarvaHost::Field { .. } => unreachable!("a colony's home is a stand or a vine"),
            LarvaHost::Stand(id) => {
                let fv = flora.view();
                let s = fv.stands.iter().find(|s| s.id == id).expect("the stand");
                assert_eq!(a.site, s.site, "its site is its host's");
                close(a.pose.x, (f64::from(s.site.x) + 0.5) * V, "at the host's column centre (x)");
                close(a.pose.z, (f64::from(s.site.z) + 0.5) * V, "at the host's column centre (z)");
                let (lo, hi) = crate::larva::crown_band(&fv, s).expect("a crown");
                assert!(a.pose.y_m >= lo && a.pose.y_m <= hi, "inside the crown band: {} in {lo}..{hi}", a.pose.y_m);
            }
            LarvaHost::Vine(id) => assert_eq!(a.site, vine_root(&flora, id), "at the vine's root"),
        }
    }
    for t in 0..(4 * stride(&fauna)) {
        fauna.step(&world, &mut flora);
        for a in &start {
            let now = animal(&fauna, a.id);
            assert_eq!(now.pose, a.pose, "tick {t}: its pose never changes");
            assert_eq!(now.site, a.site, "tick {t}: its site never changes");
            assert_eq!(now.anchor, a.anchor, "tick {t}: its anchor holds");
        }
    }
}

/// **A colony is never a hunter's prey target** (plan §2, §6). No hunter's default prey table
/// lists the colony; and even with every hunter's table forced to list it (fixture),
/// `is_prey_of` refuses an anchored body — for every hunter at every body size — and a hungry
/// lanternjaw under the tree never strikes one.
#[test]
fn a_colony_is_never_a_hunters_prey_target() {
    let defaults = crate::larva::insect_config();
    for f in Founder::ALL {
        if let Some(h) = defaults.founder(f).hunter {
            assert!(!h.hunts(COL), "{}'s prey table lists no colony", f.name());
        }
    }
    let mut cfg = crate::rhythm::fixed_config();
    for p in &mut cfg.founders {
        p.active = Activity::Always;
        if let Some(h) = p.hunter.as_mut() {
            h.prey[COL.index()] = true;
            h.prey_weight[COL.index()] = 1.0;
            h.prey_juveniles_only[COL.index()] = false;
            h.prey_ashore_only[COL.index()] = false;
        }
    }
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let mut fauna = Fauna::new(cfg);
    let t = table(&fauna);
    let c = colony_on(&mut fauna, &world, &flora, LarvaHost::Stand(tree.1), t.world_found_workers, 0.0);
    let col = animal(&fauna, c);
    for f in Founder::ALL {
        if fauna.config().founder(f).hunter.is_none() {
            continue;
        }
        if fauna.apply(&world, Command::IntroduceFounder { x: 20, z: 9, founder: f, stores: StartingStores { body: 1.0, reserve: 0.2 }, heading_rad: 0.0 }) {
            let mut h = *fauna.animals().last().expect("introduced");
            for size in [0.2, 1.0, 5.0] {
                h.body = size * fauna.config().founder(f).core.body_max;
                assert!(!crate::predation::is_prey_of(fauna.config(), &h, &col), "{} at {size} of body_max takes no colony", f.name());
            }
        }
    }
    assert!(fauna.apply(&world, Command::IntroduceFounder { x: 20, z: 7, founder: Founder::Lanternjaw, stores: StartingStores { body: 1.0, reserve: 0.3 }, heading_rad: 0.0 }));
    let lj = fauna.animals().last().expect("introduced").id;
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(lj, crate::heuristic(Founder::Lanternjaw, teachers)));
    for _ in 0..2000 {
        fauna.step(&world, &mut flora);
        if let Some(s) = fauna.view().animal(lj).and_then(|a| a.strike) {
            assert_ne!(s.prey, c, "no strike begins on a colony");
        }
    }
    assert_eq!(fauna.view().ledger.strikes_on_by_founder[COL.index()], 0, "no strike on a colony");
    assert!(alive(&fauna, c));
}

// ------------------------------------------------------------------ 10. budding

/// A row of three crowned vaulttrees (home, near, far) and a colony of `workers` on the home
/// tree with its heuristic; with `guard_others`, small inert colonies on the other two.
/// Turnover and attack off, the pool fills fast (fixture).
fn bud_world(workers_over_split: f64, guard_others: bool) -> (World, Flora, Fauna, u64, [(Site, u64); 3]) {
    let mut cfg = with_colony(|t| {
        t.attack_m2_per_h = 0.0;
        t.worker_death_per_s = 0.0;
        t.sap_workers_per_m2 = 0.0;
        // fixture: the excess flows into the pool within a few steps.
        t.swarm_per_h = 36.0;
        t.bud_range_m = 0.0;
    });
    prompt(&mut cfg);
    let world = world(48, 64, 16);
    let mut flora = Flora::new(flora_config());
    let trees = [vaulttree(&mut flora, &world, 16, 8), vaulttree(&mut flora, &world, 22, 8), vaulttree(&mut flora, &world, 34, 8)];
    let mut fauna = Fauna::new(cfg);
    let t = table(&fauna);
    if guard_others {
        for tr in &trees[1..] {
            // fixture: under their split, so they never bud themselves.
            let _ = colony_on(&mut fauna, &world, &flora, LarvaHost::Stand(tr.1), t.min_workers * 2.0, 0.0);
        }
    }
    let workers = t.split_workers + workers_over_split * t.found_workers;
    let id = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(trees[0].1), workers, 0.0);
    (world, flora, fauna, id, trees)
}

/// **Law 10: a colony buds only above its split and only toward an unguarded host** (§10.10,
/// §4). Above `split_workers` with unguarded hosts, its excess fills the swarm pool and at
/// `found_workers` it sends one daughter: born `native`, `mother` the colony, its body the
/// found size, anchored to the nearest unguarded host; the mother's `reproduction.given` rises
/// by the daughter's organic matter and the pair's matter is conserved; the daughter's
/// lifespan is a newborn's draw of the colony's median (read from config). Under its split,
/// or with every other host guarded, the pool stays empty and it never buds.
#[test]
fn a_colony_buds_only_above_its_split_and_only_toward_an_unguarded_host() {
    let (world, mut flora, mut fauna, id, trees) = bud_world(3.0, false);
    let t = table(&fauna);
    let found = t.found_workers * t.worker_organic;
    let mut daughter = None;
    let mut before = (animal(&fauna, id), 0.0);
    for _ in 0..400 {
        before = (animal(&fauna, id), stores(&animal(&fauna, id))[0]);
        let born = colony_step(&mut fauna, &world, &mut flora);
        if let Some(d) = born.first() {
            assert_eq!(born.len(), 1, "one swarm at a time");
            daughter = Some(*d);
            break;
        }
    }
    let d = daughter.expect("a colony above its split with unguarded hosts buds");
    let mother = animal(&fauna, id);
    assert_eq!(d.founder, Some(COL));
    assert_eq!(d.mother, Some(id), "the daughter carries its mother");
    assert!(d.reproduction.native, "born in the world");
    close(d.body, found, "its body is found_workers of workers");
    assert_eq!(d.anchor.map(|a| a.host), Some(LarvaHost::Stand(trees[1].1)), "anchored to the nearest unguarded host");
    close(mother.reproduction.given - before.0.reproduction.given, d.stored_organic(), "the mother's given rises by the daughter");
    close(before.1 - stores(&mother)[0], d.stored_organic(), "the swarm's matter left the mother");
    assert_eq!(fauna.view().ledger.colony.buds, 1, "counted");
    let core = fauna.config().founder(COL).core;
    let life = fauna.config().life;
    let (lo, hi) = { let (a, b) = crate::lifespan_bounds(&life); (a * core.lifespan_median_s, b * core.lifespan_median_s) };
    let span = d.lifespan_ticks as f64 * DT;
    assert!(span >= lo - DT && span <= hi + DT, "a newborn's lifespan draw: {span} s in {lo}..{hi}");

    // Under its split: no pool, no bud.
    let (world, mut flora, mut fauna, id, _) = bud_world(-0.5, false);
    for _ in 0..200 {
        assert!(colony_step(&mut fauna, &world, &mut flora).is_empty(), "no bud under the split");
        assert_eq!(colony::swarm_pool(&animal(&fauna, id)), 0.0, "no pool under the split");
    }
    // Every other host guarded: no pool, no bud.
    let (world, mut flora, mut fauna, id, _) = bud_world(3.0, true);
    for _ in 0..200 {
        assert!(colony_step(&mut fauna, &world, &mut flora).is_empty(), "no bud with no unguarded host");
        assert_eq!(colony::swarm_pool(&animal(&fauna, id)), 0.0, "no pool with no unguarded host");
    }
    assert_eq!(fauna.view().ledger.colony.buds, 0);
}

// ------------------------------------------------------------------ 11. host loss

/// **Law 11: a colony whose host dies absconds if large enough, else dies** (§10.11, §2,
/// §12.5). Two crowned vaulttrees; the home tree is cleared. A colony of at least
/// `found_workers` moves its anchor (and pose) to the other tree, once, counted as an
/// abscond; one under it departs `Starved`, counted `died_host_lost`. A colony whose host is
/// only stripped bare stays anchored to it.
#[test]
fn a_colony_whose_host_dies_absconds_if_large_enough_else_dies() {
    let arm = |workers: fn(&ColonyTable) -> f64, clear: bool| {
        let mut cfg = with_colony(|t| {
            t.attack_m2_per_h = 0.0;
            t.worker_death_per_s = 0.0;
            t.sap_workers_per_m2 = 0.0;
            t.swarm_per_h = 0.0;
        });
        prompt(&mut cfg);
        let world = world(48, 64, 16);
        let mut flora = Flora::new(flora_config());
        let home = vaulttree(&mut flora, &world, 16, 8);
        let other = vaulttree(&mut flora, &world, 28, 8);
        let mut fauna = Fauna::new(cfg);
        let w = workers(&table(&fauna));
        let id = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(home.1), w, 0.0);
        if clear {
            assert!(flora.apply(&world, FloraCommand::Clear { x: 16, z: 8 }), "fixture: the home tree is cleared");
        } else {
            let _ = flora.take_foliage_by_insects(home.0, 1.0e9);
        }
        for _ in 0..(4 * stride(&fauna)) {
            fauna.step(&world, &mut flora);
        }
        (fauna, id, home, other)
    };
    // Large enough: it absconds to the other tree.
    let (fauna, id, _, other) = arm(|t| 2.0 * t.found_workers, true);
    let a = fauna.view().animal(id).copied().expect("a large colony survives its host");
    assert_eq!(a.anchor.map(|x| x.host), Some(LarvaHost::Stand(other.1)), "anchored to the nearest unguarded host");
    assert_eq!(a.site, other.0, "and stands there");
    assert_eq!(fauna.view().ledger.colony.absconds, 1, "one abscond");
    // Too small: it dies Starved.
    let (fauna, id, _, _) = arm(|t| 0.5 * (t.min_workers + t.found_workers), true);
    assert!(!alive(&fauna, id), "a small colony dies with its host");
    assert_eq!(fauna.view().ledger.departed_founder(COL, Departure::Starved), 1, "departed Starved");
    assert_eq!(fauna.view().ledger.colony.died_host_lost, 1, "counted as host loss");
    assert_eq!(fauna.view().ledger.colony.absconds, 0);
    // Stripped, not gone: it stays.
    let (fauna, id, home, _) = arm(|t| 2.0 * t.found_workers, false);
    let a = fauna.view().animal(id).copied().expect("it lives");
    assert_eq!(a.anchor.map(|x| x.host), Some(LarvaHost::Stand(home.1)), "a stripped host keeps its colony");
    assert_eq!(fauna.view().ledger.colony.absconds, 0);
}

// ------------------------------------------------------------------ 12. world founding

/// **Law 12: world founding guards every crowned vaulttree and every uncovered big vine**
/// (§10.12, §4). Two crowned vaulttrees, a young uncrowned one, a big vine far from every
/// tree, a big vine within `forage_m` of a tree, and a small vine. "Big" is set between the
/// two vine sizes (fixture: `big_vine_leaf` from the fixture's own leaf). Founding puts one
/// motherless colony of `world_found_workers` on each crowned tree and on the far big vine,
/// and none on the young tree, the covered big vine or the small vine.
#[test]
fn world_founding_guards_every_crowned_vaulttree_and_every_uncovered_big_vine() {
    let forage = crate::larva::insect_config().colony.forage_m;
    let far_z = 4 + ((forage + 1.5) / V).ceil() as u32;
    let world = world(40, 64, far_z + 12);
    let mut flora = Flora::new(flora_config());
    let trees = [vaulttree(&mut flora, &world, 20, 4), vaulttree(&mut flora, &world, 30, 4)];
    let young = vaulttree_of(&mut flora, &world, 36, 4, 0.02);
    {
        let fv = flora.view();
        assert!(!crate::larva::stand_hosts(&fv, fv.stand_at(young.0).expect("young")), "fixture: the young tree is uncrowned");
    }
    let covered = vine_patch(&mut flora, &world, 4, 4, 8);
    let small = vine_patch(&mut flora, &world, 14, 1, 2);
    let far = vine_patch(&mut flora, &world, far_z, 4, 8);
    let leaf_mass = flora.config().latticevine.leaf_mass;
    let leaf = |id: u64| flora.view().cover.iter().filter(|f| f.owner == id).map(|f| f.leafiness * leaf_mass).sum::<f64>();
    let mean_crowned = {
        let fv = flora.view();
        trees.iter().map(|t| fv.edible_foliage(fv.stand_at(t.0).expect("tree"))).sum::<f64>() / trees.len() as f64
    };
    let (big_leaf, small_leaf) = (leaf(far.0), leaf(small.0));
    assert!(big_leaf > small_leaf, "fixture: the big vines are leafier");
    assert!((leaf(covered.0) - big_leaf).abs() <= 1e-9 * big_leaf, "fixture: both big vines alike");
    for t in &trees {
        assert!(site_distance(&world, vine_root(&flora, far.0), t.0) > forage, "fixture: the far vine is beyond every tree's reach");
    }
    assert!(site_distance(&world, vine_root(&flora, covered.0), trees[0].0) < forage, "fixture: the covered vine is in a tree's reach");
    let mut cfg = crate::larva::insect_config();
    // fixture: "big" between the fixture's two vine sizes.
    cfg.colony.big_vine_leaf = 0.5 * (big_leaf + small_leaf) / mean_crowned;
    let mut fauna = Fauna::new(cfg);
    let n = fauna.found_colonies(&world, &flora);
    let t = table(&fauna);
    let cols = colonies(&fauna);
    assert_eq!(n, cols.len(), "it reports what it founded");
    let guarded = |h: LarvaHost| cols.iter().filter(|a| a.anchor.map(|x| x.host) == Some(h)).count();
    for tr in &trees {
        assert_eq!(guarded(LarvaHost::Stand(tr.1)), 1, "every crowned vaulttree has one colony");
    }
    assert_eq!(guarded(LarvaHost::Vine(far.0)), 1, "the uncovered big vine has one");
    assert_eq!(guarded(LarvaHost::Stand(young.1)), 0, "no colony on an uncrowned tree");
    assert_eq!(guarded(LarvaHost::Vine(covered.0)), 0, "none on a big vine in a nest's reach");
    assert_eq!(guarded(LarvaHost::Vine(small.0)), 0, "none on a small vine");
    for a in &cols {
        assert_eq!(a.mother, None, "founded colonies are motherless");
        close(a.body, t.world_found_workers * t.worker_organic, "founded at world_found_workers");
    }
    assert_eq!(crate::larva::insect_config().founder(COL).founding_count, 0, "founding is off by default (training worlds unchanged)");
}

// ------------------------------------------------------------------ 13. conservation

/// **Law 13: colony flows conserve matter** (§10.13). A tree colony (sap top-up on) and a
/// vine colony reaching it, larvae on both hosts, over an hour of colony steps with budding
/// allowed: at every step, for organic matter, mineral and energy, larva tissue taken + sap +
/// fruit = the change in every colony's stores (body, brood, pool; daughters included) +
/// turnover litter + excretion; and both layers' books close.
#[test]
fn colony_flows_conserve_matter() {
    let mut cfg = crate::larva::insect_config();
    frozen_larvae(&mut cfg);
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, 10, 4);
    let (vine, _) = vine_patch(&mut flora, &world, 4, 2, 8);
    let mut fauna = Fauna::new(cfg);
    assert!(site_distance(&world, tree.0, vine_root(&flora, vine)) < table(&fauna).forage_m, "fixture: the reaches overlap");
    let body = larva_body(&fauna);
    larvae(&mut fauna, LarvaHost::Stand(tree.1), tree.0, 150.0, body);
    larvae(&mut fauna, LarvaHost::Vine(vine), vine_root(&flora, vine), 80.0, body);
    let t = table(&fauna);
    let _ = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(tree.1), t.split_workers, 0.0);
    let _ = keeper_on(&mut fauna, &world, &flora, LarvaHost::Vine(vine), t.world_found_workers, 0.0);
    let total = |f: &Fauna| colonies(f).iter().map(stores).fold([0.0; 3], |s, x| [s[0] + x[0], s[1] + x[1], s[2] + x[2]]);
    let steps = (3600.0 / dt_colony(&fauna)).ceil() as usize;
    for k in 0..steps {
        let (s0, l0, k0) = (total(&fauna), fauna.view().ledger.colony, fauna.view().ledger.larva.eaten_colony_out);
        colony_step(&mut fauna, &world, &mut flora);
        let (s1, l1, k1) = (total(&fauna), fauna.view().ledger.colony, fauna.view().ledger.larva.eaten_colony_out);
        let d = |a: Books, b: Books| [b.organic - a.organic, b.mineral - a.mineral, b.energy - a.energy];
        let (kill, sap, fruit) = (d(k0, k1), d(l0.sap_in, l1.sap_in), d(l0.fruit_in, l1.fruit_in));
        let (turn, excess) = (d(l0.turnover_out, l1.turnover_out), d(l0.excess_out, l1.excess_out));
        for (c, name) in ["organic", "mineral", "energy"].iter().enumerate() {
            let inflow = kill[c] + sap[c] + fruit[c];
            let outflow = turn[c] + excess[c];
            let change = s1[c] - s0[c];
            assert!(
                (change - (inflow - outflow)).abs() <= 1e-9 * s0[c].abs().max(inflow.abs()).max(1e-12),
                "step {k}, {name}: stores changed {change}, in {inflow}, out {outflow}"
            );
        }
        layers_close(&fauna, &flora, "colony flows");
    }
    let l = fauna.view().ledger;
    assert!(l.larva.eaten_colony_out.organic > 0.0, "fixture: the colonies killed larvae");
    assert!(l.colony.sap_in.organic > 0.0, "fixture: the tree colony took sap");
    assert!(l.colony.turnover_out.organic > 0.0, "fixture: workers died");
}

// ------------------------------------------------------------------ 14. the score

/// **Law 14 (the fauna half): the colony's score is net energy** (§10.14). `E` is body +
/// brood + swarm pool ([`colony::energy`]); with every flow but budding off, a bud moves `E`
/// from the mother to her `given` and nowhere else (`E_end − E_start + E_given` is zero over
/// it), and a colony that dies is gone (the trainer reads `E_end = 0`: the search-side file).
#[test]
fn the_colony_score_is_net_energy() {
    let (world, mut flora, mut fauna, id, _) = bud_world(3.0, false);
    let a = animal(&fauna, id);
    close(colony::energy(&a), a.body + colony::brood(&a) + colony::swarm_pool(&a), "E is body + brood + pool");
    let (e0, g0) = (colony::energy(&a), a.reproduction.given);
    let mut budded = false;
    for _ in 0..400 {
        if !colony_step(&mut fauna, &world, &mut flora).is_empty() {
            budded = true;
            break;
        }
    }
    assert!(budded, "fixture: it budded");
    let a = animal(&fauna, id);
    let net = colony::energy(&a) - e0 + (a.reproduction.given - g0);
    assert!(net.abs() <= 1e-9 * e0, "a bud is no loss to the mother's score: net {net} of {e0}");
    assert!(a.reproduction.given > g0, "its given rose");
}

// ------------------------------------------------------------------ 15. colony off

/// Every other lineage and larvae in a small world, no colony body: the world after `n` ticks
/// under `cfg`.
fn colony_free_run(cfg: FaunaConfig, n: usize) -> (Vec<Animal>, crate::larva::LarvaField, crate::FaunaLedger, u64) {
    let world = world(48, 64, 16);
    let mut flora = Flora::new(FloraConfig::default());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let mut fauna = Fauna::new(cfg);
    let body = larva_body(&fauna);
    larvae(&mut fauna, LarvaHost::Stand(tree.1), tree.0, 60.0, body);
    let teachers = fauna.config().teachers;
    for (k, f) in Founder::ALL.into_iter().filter(|f| *f != COL).enumerate() {
        let x = 8 + 4 * k as i64;
        if f == BW {
            let _ = fauna.apply(&world, Command::IntroduceAloft { pose: Pose { x: x as f64 * V, z: 2.0, heading_rad: EAST, y_m: 1.5 }, founder: f, stores: StartingStores::FULL });
        } else {
            let _ = fauna.apply(&world, Command::IntroduceFounder { x, z: 8, founder: f, stores: StartingStores { body: 1.0, reserve: 0.4 }, heading_rad: EAST });
        }
        if let Some(a) = fauna.animals().last().copied() {
            let _ = fauna.set_controller(a.id, crate::heuristic(a.founder.expect("a lineage"), teachers));
        }
    }
    for _ in 0..n {
        fauna.step(&world, &mut flora);
    }
    let v = fauna.view();
    (v.animals.to_vec(), v.larvae.clone(), *v.ledger, flora.view().organic().to_bits())
}

/// **Law 15: with no colony bodies, the colony's knobs reach nothing** (§10.15: a world steps
/// exactly as before the build). Colony founding is off by default; a world with every other
/// lineage and larvae, and no colony, steps byte-identically whether the colony table and the
/// colony's physiology hold their defaults or wildly different values; nothing is booked to a
/// colony, and the larvae lose nothing to one.
#[test]
fn colony_off_leaves_the_world_unchanged() {
    assert_eq!(crate::larva::insect_config().founder(COL).founding_count, 0, "colonies are off by default");
    let base = crate::larva::insect_config();
    let mut moved = crate::larva::insect_config();
    {
        let t = &mut moved.colony;
        t.attack_m2_per_h *= 7.0;
        t.handling_s *= 0.3;
        t.colony_yield *= 2.0;
        t.worker_death_per_s *= 5.0;
        t.brood_s *= 0.2;
        t.sap_workers_per_m2 *= 9.0;
        t.forage_m *= 3.0;
        t.vine_efficiency = 1.0;
        t.split_workers *= 0.1;
        t.found_workers *= 0.5;
        t.swarm_per_h *= 10.0;
        t.deter_below = 1.0;
        t.deter = 1.0;
        t.bud_range_m = 1.0;
        t.defend_cost *= 4.0;
        let c = &mut moved.founders[COL.index()];
        c.core.lifespan_median_s *= 0.1;
        c.intent.hold_s = 0.0;
    }
    let n = 3 * colony::stride_ticks(&base) as usize + 10;
    let (a, la, ga, fa) = colony_free_run(base, n);
    let (b, lb, gb, fb) = colony_free_run(moved, n);
    assert!(a.iter().all(|x| x.founder != Some(COL)), "fixture: no colony");
    assert_eq!(a, b, "every body is the same");
    assert_eq!(la, lb, "the larva field is the same");
    assert_eq!(fa, fb, "the flora's matter is the same");
    assert_eq!(ga, gb, "the fauna's books are the same");
    assert_eq!(ga.colony, Default::default(), "nothing booked to a colony");
    assert_eq!(ga.larva.eaten_colony, 0.0, "no larva lost to a colony");
}

// ------------------------------------------------------------------ the menu (plan §5, revised)

/// **The colony's menu** (§5 as revised with Behaviour AI §5.1): `forage` with an optional Host
/// place subject, `defend` and `bud` with none, no `hold`, and the masked spares.
#[test]
fn the_colony_menu_is_forage_defend_bud_without_hold() {
    let m = menu_of(COL);
    let named: Vec<&str> = m.named.iter().map(|o| o.name).collect();
    for name in ["forage", "defend", "bud"] {
        assert!(named.contains(&name), "the menu holds {name}: {named:?}");
    }
    assert_eq!(m.named.len(), 3, "and nothing else: {named:?}");
    assert!(m.index("hold").is_none(), "no hold");
    assert_eq!(m.spare, SPARE_INTENTS);
    let need = |n: &str| m.named[m.index(n).expect("named")].need;
    assert_eq!(need("forage"), Need::Optional(Fits::Place(PlaceKind::Host)));
    assert_eq!(need("defend"), Need::Nothing);
    assert_eq!(need("bud"), Need::Nothing);
    assert!(PlaceKind::ALL.contains(&PlaceKind::Host), "Host is a place kind");
    assert_eq!(PlaceKind::Host.index(), PlaceKind::ALL.len() - 1, "appended last, so no other kind moves");
}

/// A colony world for the menu cases: a home tree with larvae, a reach tree within `forage_m`
/// with larvae, an unguarded tree in bud range; the colony holds `pool` workers in its pool.
fn menu_world(pool: f64, guard_rest: bool) -> (World, Flora, Fauna, u64, [(Site, u64); 3]) {
    let mut cfg = with_colony(|t| {
        t.worker_death_per_s = 0.0;
        t.sap_workers_per_m2 = 0.0;
        t.swarm_per_h = 0.0;
        t.bud_range_m = 0.0;
    });
    frozen_larvae(&mut cfg);
    prompt(&mut cfg);
    let world = world(48, 64, 16);
    let mut flora = Flora::new(flora_config());
    let trees = [vaulttree(&mut flora, &world, 16, 8), vaulttree(&mut flora, &world, 21, 8), vaulttree(&mut flora, &world, 36, 8)];
    let mut fauna = Fauna::new(cfg);
    assert!(site_distance(&world, trees[0].0, trees[1].0) < table(&fauna).forage_m, "fixture: the reach tree is in reach");
    let body = larva_body(&fauna);
    for tr in &trees[..2] {
        larvae(&mut fauna, LarvaHost::Stand(tr.1), tr.0, 100.0, body);
    }
    let t = table(&fauna);
    if guard_rest {
        for tr in &trees[1..] {
            let _ = colony_on(&mut fauna, &world, &flora, LarvaHost::Stand(tr.1), t.min_workers * 2.0, 0.0);
        }
    }
    let id = colony_on(&mut fauna, &world, &flora, LarvaHost::Stand(trees[0].1), t.world_found_workers, pool);
    (world, flora, fauna, id, trees)
}

/// **Bud is valid only when the pool holds `found_workers` and an unguarded host is in
/// range; forage and defend always** (§5's table). A brain on the colony reads the mask at
/// each sample: bud masked with a short pool, open with a full pool and an unguarded tree,
/// masked again with a full pool and every other host guarded.
#[test]
fn bud_is_valid_only_with_a_full_pool_and_an_unguarded_host_in_range() {
    let m = menu_of(COL);
    let (forage, defend, bud) = (m.index("forage").unwrap(), m.index("defend").unwrap(), m.index("bud").unwrap());
    let found = crate::larva::insect_config().colony.found_workers;
    for (pool, guard_rest, open) in [(0.5 * found, false, false), (found, false, true), (found, true, false)] {
        let (world, mut flora, mut fauna, id, _) = menu_world(pool, guard_rest);
        let h = Hold::new("forage", None, BodyActions::default());
        hold(&mut fauna, id, &h);
        for _ in 0..3 {
            colony_step(&mut fauna, &world, &mut flora);
        }
        let seen = h.seen.lock().unwrap();
        assert!(!seen.is_empty(), "the colony's brain was sampled");
        for s in seen.iter() {
            assert!(s.mask[forage] && s.mask[defend], "forage and defend are always valid");
            assert_eq!(s.mask[bud], open, "pool {pool} of {found}, others guarded {guard_rest}: bud valid = {open}");
        }
    }
}

/// **Each action acts only under its intent** (§5: focus under forage, defend under defend,
/// release under bud). A brain answers every body action at full strength under each intent,
/// its subject the reach tree's row: only under `defend` is the colony defending; only under
/// `bud` is the pool released; under `defend` and `bud` the hosts lose exactly what they lose
/// to a colony foraging with no focus, and under `forage` the focused host loses more.
#[test]
fn each_colony_action_acts_only_under_its_intent() {
    let found = crate::larva::insect_config().colony.found_workers;
    // Each arm: per-host takes in the first step, whether it defended, whether it budded.
    let arm = |name: &str, body: BodyActions| {
        let (world, mut flora, mut fauna, id, trees) = menu_world(found, false);
        let h = Hold::new(name, Some(1), body);
        hold(&mut fauna, id, &h);
        let hosts = [LarvaHost::Stand(trees[0].1), LarvaHost::Stand(trees[1].1)];
        let n0 = hosts.map(|k| host_count(&fauna, k));
        let born = colony_step(&mut fauna, &world, &mut flora);
        let n1 = hosts.map(|k| host_count(&fauna, k));
        let seen = h.seen.lock().unwrap();
        let s = seen.first().expect("a sample").clone();
        assert_eq!(s.kinds[1], crate::subjects::RowKind::Place, "fixture: row 1 is a host");
        ([n0[0] - n1[0], n0[1] - n1[1]], colony::defending(&animal(&fauna, id)), !born.is_empty())
    };
    let (spread, d0, b0) = arm("forage", BodyActions::default());
    assert!(!d0 && !b0, "fixture: foraging with no focus neither defends nor buds");
    let (focused, d1, b1) = arm("forage", all_on());
    let (defended, d2, b2) = arm("defend", all_on());
    let (budding, d3, b3) = arm("bud", all_on());
    assert!(!d1 && d2 && !d3, "defend acts only under defend: {d1} {d2} {d3}");
    assert!(!b1 && !b2 && b3, "release acts only under bud: {b1} {b2} {b3}");
    for k in 0..2 {
        close(defended[k], spread[k], "focus is idle under defend");
        close(budding[k], spread[k], "focus is idle under bud");
    }
    assert!(focused[1] > spread[1], "focus under forage takes more from its subject host: {} against {}", focused[1], spread[1]);
}

/// **Host slots are in proximity order and keep their host as larva counts change** (§5). A
/// brain on the colony reads its candidate rows over many samples while the larvae on the
/// hosts change (taken, then added): the valid rows are place rows, nearest first (proximity
/// non-increasing), the home host's row first; and each row keeps its key at every sample.
#[test]
fn host_slots_are_nearest_first_and_keep_their_host_as_larvae_change() {
    let (world, mut flora, mut fauna, id, trees) = menu_world(0.0, false);
    let h = Hold::new("forage", None, BodyActions::default());
    hold(&mut fauna, id, &h);
    let body = larva_body(&fauna);
    for k in 0..12 {
        colony_step(&mut fauna, &world, &mut flora);
        // Shift the larvae between hosts so their counts cross.
        let (a, b) = (LarvaHost::Stand(trees[0].1), LarvaHost::Stand(trees[1].1));
        if k % 2 == 0 {
            let _ = fauna.lane(|cx| crate::larva::colony_take(cx, a, 0.9));
            larvae(&mut fauna, b, trees[1].0, 300.0, body);
        } else {
            let _ = fauna.lane(|cx| crate::larva::colony_take(cx, b, 0.9));
            larvae(&mut fauna, a, trees[0].0, 300.0, body);
        }
    }
    let seen = h.seen.lock().unwrap();
    assert!(seen.len() >= 6, "fixture: many samples");
    let first = &seen[0];
    let valid: Vec<usize> = (0..first.valid.len()).filter(|&r| first.valid[r] > 0.0).collect();
    assert!(valid.len() >= 2, "fixture: the home and reach hosts are slotted");
    for s in seen.iter() {
        assert_eq!(s.keys, first.keys, "each row keeps its host");
        for w in valid.windows(2) {
            assert!(s.proximity[w[0]] >= s.proximity[w[1]], "nearest first: {:?}", s.proximity);
        }
        for &r in &valid {
            assert_eq!(s.kinds[r], crate::subjects::RowKind::Place, "a host row is a place row");
        }
    }
    let home = crate::subjects::subject_key(intent::Subject::Place {
        kind: PlaceKind::Host,
        x: (f64::from(trees[0].0.x) + 0.5) * V,
        z: (f64::from(trees[0].0.z) + 0.5) * V,
        y_m: 0.0,
        seen_tick: 0,
    });
    assert_eq!(first.keys[valid[0]], home, "the home host is the first row");
}

/// **`ColonyKeeper` writes `intent.proposal` and `proposal_subject` every sample** (§5): over
/// many colony samples its record is stamped at every one; while it forages the proposal is
/// `forage` with no subject; with a full pool and an unguarded host it proposes `bud` on the
/// sample it releases (and buds), and `forage` again after.
#[test]
fn colony_keeper_writes_its_proposal_at_every_sample() {
    let m = menu_of(COL);
    let (forage, bud) = (m.index("forage").unwrap(), m.index("bud").unwrap());
    let (world, mut flora, mut fauna, id, _) = menu_world(0.0, false);
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::heuristic(COL, teachers)));
    for _ in 0..6 {
        colony_step(&mut fauna, &world, &mut flora);
        let r = animal(&fauna, id).intent;
        assert_eq!(r.sample_tick, fauna.tick, "stamped at every sample");
        assert_eq!(usize::from(r.proposal), forage, "it proposes forage");
        assert!(r.proposal_subject.is_none(), "with no subject");
    }
    let found = crate::larva::insect_config().colony.found_workers;
    let (world, mut flora, mut fauna, id, _) = menu_world(found, false);
    assert!(fauna.set_controller(id, crate::heuristic(COL, teachers)));
    let mut released = false;
    for _ in 0..6 {
        let born = colony_step(&mut fauna, &world, &mut flora);
        let r = animal(&fauna, id).intent;
        assert_eq!(r.sample_tick, fauna.tick, "stamped at every sample");
        if !born.is_empty() {
            assert_eq!(usize::from(r.proposal), bud, "it proposes bud on the sample it releases");
            released = true;
        } else if released {
            assert_eq!(usize::from(r.proposal), forage, "and forage after");
        }
    }
    assert!(released, "a full pool with an unguarded host is released");
}

// ------------------------------------------------------------------ the life cap (plan §12.4)

/// **A colony older than its drawn lifespan departs by age** (§12.4: the ~48 h cap, ×U[.8,1.2]).
/// The default colony has a lifespan (read from config, > 0, never pinned). With a short
/// median (fixture) and nothing able to starve it, a colony lives until its own
/// `lifespan_ticks` and departs `Aged` then, not before.
#[test]
fn a_colony_older_than_its_lifespan_departs_by_age() {
    assert!(crate::larva::insect_config().founder(COL).core.lifespan_median_s > 0.0, "a colony has a lifespan cap");
    let mut cfg = with_colony(inert);
    let s = colony::stride_ticks(&cfg) as f64 * DT;
    // fixture: a lifespan of a few colony steps.
    cfg.founders[COL.index()].core.lifespan_median_s = 5.0 * s;
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, 20, 8);
    let mut fauna = Fauna::new(cfg);
    let t = table(&fauna);
    let id = keeper_on(&mut fauna, &world, &flora, LarvaHost::Stand(tree.1), t.world_found_workers, 0.0);
    let a = animal(&fauna, id);
    assert!(a.lifespan_ticks > 0, "it drew a lifespan");
    let limit = a.lifespan_ticks.saturating_sub(a.age_ticks);
    for _ in 0..limit.saturating_sub(1) {
        fauna.step(&world, &mut flora);
        assert!(alive(&fauna, id), "not before its lifespan");
    }
    // Its death check may wait for its own step phase (its stride).
    for _ in 0..(stride(&fauna) + 2) {
        fauna.step(&world, &mut flora);
    }
    assert!(!alive(&fauna, id), "gone once past its lifespan");
    assert_eq!(fauna.view().ledger.departed_founder(COL, Departure::Aged), 1, "departed Aged");
}

// The `Anchor` type is named so a stale import is caught when the file is wired in.
#[allow(dead_code)]
fn _anchor_is_a_type(a: Anchor) -> LarvaHost {
    a.host
}
