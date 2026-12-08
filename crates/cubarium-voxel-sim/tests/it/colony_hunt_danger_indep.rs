//! HUNT-DANGER, independent pass: a hunt order whose target belongs to a lineage that hunts
//! colonists weighs as danger 1 on the work, whatever the target is doing and whether or not the
//! colonist senses it (`crates/cubarium-voxel-colony/src/offer.rs`, module note).
//!
//! Expectations come from the rule as the module note states it, with every knob set here:
//! danger allowance = `danger_allow + allow_per_dot × (dots − normal)`, × `(1 + amplitude × bold)`;
//! a burden over its allowance refuses (equal is taken). With `danger_allow` 0.25, `allow_per_dot`
//! 0.5, normal 3 of 5 and a bold amplitude of 0.5, danger 1 is covered only at
//! `0.25 + 0.5 × (d − 3)` × `(1 + 0.5 b)` ≥ 1: never for b = −1, at d = 5 for b = 0, at d ≥ 4 for
//! b = +1. `danger_radius_m` is 0, so no sensed threat near the work weighs; a test's danger
//! comes from the quarry or from fear, and fear is checked to be 0.
//!
//! The predation relation is the fauna config's hunter prey lists: each scene writes the entries
//! it relies on, and one test flips them to show the outcome follows the data, not the species.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{DesignationKind, Refuse, Status};
use cubarium_voxel_fauna::{Activity, ActiveWindow, BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig, Temperament};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
const NORMAL: u8 = 3;
const LEVELS: u8 = 5;
/// The colonist lineage's bold amplitude (set, not read from the defaults).
const BOLD_AMP: f64 = 0.5;

/// The pack predator, by its code identifier.
const HOUND: Founder = Founder::Chorister;
/// A grazer lineage, harmless to colonists unless a test says otherwise.
const GRAZER: Founder = Founder::Browser;

/// What a scene varies.
#[derive(Clone, Copy)]
struct Scene {
    /// World width in voxels (a ring).
    width: u32,
    /// The hound's column x (z = 6) and whether its lineage is awake at all hours.
    hound_x: u32,
    hound_awake: bool,
    /// Whether the hound's lineage has colonists on its prey list.
    hound_hunts_colonists: bool,
    /// Whether the grazer's lineage is given a hunter table with colonists on its prey list.
    grazer_hunts_colonists: bool,
    /// The colonist's bold score and heading.
    bold: f64,
    heading_rad: f64,
}

impl Default for Scene {
    fn default() -> Scene {
        Scene { width: 32, hound_x: 20, hound_awake: false, hound_hunts_colonists: true, grazer_hunts_colonists: false, bold: 0.0, heading_rad: 0.0 }
    }
}

struct Built {
    sim: Sim,
    me: u64,
    hound: u64,
    grazer: u64,
}

fn knobs() -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.gather.wood_s_per_org = 0.1;
    k.sleep.go_below = 0.0;
    let o = &mut k.orders;
    o.levels = LEVELS;
    o.normal = NORMAL;
    o.allow_per_dot = 0.5;
    o.danger_allow = 0.25;
    o.hunger_allow = 1.0;
    o.tired_allow = 1.0;
    o.danger_radius_m = 0.0;
    k
}

/// A colonist (its own lineage) at column (6, 6) with a store at (3, 6), the hound at
/// (`hound_x`, 6) and a grazer at (10, 6), on a flat dry ring under a day clock held at noon.
/// A lineage that is not awake at all hours is made nocturnal with no window, so it sleeps.
fn build(s: Scene) -> Built {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: s.width, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..s.width {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut config = FaunaConfig { settlement: knobs(), ..FaunaConfig::default() };
    // Keep the quarry within the hunter's physical ability in this fixture.
    config.settlement.wood_meat.strike.power = 0.5;
    config.founders[Founder::Colonist.index()].temperament.amplitude.bold = BOLD_AMP;
    let sleeps = |p: &mut cubarium_voxel_fauna::FounderPhysiology| {
        p.active = Activity::Nocturnal;
        p.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
    };
    let hound_table = {
        let p = &mut config.founders[HOUND.index()];
        p.opportunist = false;
        if s.hound_awake {
            p.active = Activity::Always;
        } else {
            sleeps(p);
        }
        let h = p.hunter.as_mut().expect("fixture: the hound lineage has a hunter table");
        h.prey[Founder::Colonist.index()] = s.hound_hunts_colonists;
        *h
    };
    {
        let p = &mut config.founders[GRAZER.index()];
        sleeps(p);
        if s.grazer_hunts_colonists {
            let mut h = hound_table;
            h.prey = [false; Founder::COUNT];
            h.prey[Founder::Colonist.index()] = true;
            p.hunter = Some(h);
            p.opportunist = false;
        } else {
            p.hunter = None;
        }
    }
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    let me = sim.spawn_colonist(At::Face { x: 6, y: TOP, z: 6 }, s.heading_rad).expect("a colonist");
    sim.fauna_mut().body_mut(me).temperament = Temperament { bold: s.bold, ..Temperament::NEUTRAL };
    colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).unwrap();
    let hound = place(&mut sim, HOUND, s.hound_x);
    let grazer = place(&mut sim, GRAZER, 10);
    Built { sim, me, hound, grazer }
}

fn place(sim: &mut Sim, founder: Founder, x: u32) -> u64 {
    match sim.edit(|e| e.place_animal(founder, At::Face { x, y: TOP, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: {founder:?}: {other:?}"),
    }
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn rests(sim: &Sim, id: u64) -> bool {
    sim.fauna().view().animals.iter().find(|a| a.id == id).is_some_and(|a| a.rest.is_some())
}

fn fear(sim: &Sim, id: u64) -> f64 {
    colony::colonist(sim.fauna(), id).expect("a colonist").3.fear
}

fn works(sim: &Sim, colonist: u64) -> Option<u64> {
    colony::colonist(sim.fauna(), colonist).and_then(|c| c.1.designation)
}

fn designation(sim: &Sim, id: u64) -> colony::Designation {
    colony::state(sim.fauna()).designations.get(id).cloned().expect("the order")
}

fn refusals(sim: &Sim, id: u64) -> Vec<(u64, Refuse)> {
    designation(sim, id).refusals.iter().map(|r| (r.by, r.why)).collect()
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

/// A hunt on body `animal` at `dots`.
fn hunt(sim: &mut Sim, animal: u64, dots: u8) -> u64 {
    let d = colony::jobs::hunt::designate(sim.fauna_mut(), animal).unwrap();
    colony::set_priority(sim.fauna_mut(), d, dots).unwrap();
    d
}

/// **Requirements 1, 3, 5.** A neutral, unafraid colonist refuses a normal hunt on a sleeping
/// predator of colonists, for danger, and takes a gather order a metre from that predator (the
/// next nearest); the hunt stays open and a bold colonist arriving later takes it at one dot more
/// (bold 1: 0.75 × 1.5 = 1.125 ≥ 1, where the neutral one's 0.75 is not).
#[test]
fn a_sleeping_predator_hunt_is_refused_for_danger_yet_open_and_other_work_is_taken() {
    let Built { mut sim, me, hound, .. } = build(Scene::default());
    let h = hunt(&mut sim, hound, NORMAL);
    let site = Site { x: 24, y: TOP, z: 6 };
    assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 10.0 }));
    let g = colony::offer(sim.fauna_mut(), DesignationKind::Gather { sites: vec![site] }, Some(NORMAL), true).unwrap();
    steps(&mut sim, 3);
    assert!(rests(&sim, hound), "fixture: the hound sleeps");
    assert_eq!(fear(&sim, me), 0.0, "fixture: the colonist is unafraid");
    assert_eq!(refusals(&sim, h), vec![(me, Refuse::Danger)], "the hunt on a sleeping predator is refused for danger");
    assert_eq!(designation(&sim, h).status, Status::Open, "a refusal leaves the hunt open");
    assert_eq!(works(&sim, me), Some(g), "the refusing colonist takes the gather beside the predator");
    assert!(refusals(&sim, g).is_empty(), "the gather is not weighed as danger");

    colony::set_priority(sim.fauna_mut(), h, NORMAL + 1).unwrap();
    let bold = sim.spawn_colonist(At::Face { x: 7, y: TOP, z: 7 }, 0.0).expect("a second colonist");
    sim.fauna_mut().body_mut(bold).temperament = Temperament { bold: 1.0, ..Temperament::NEUTRAL };
    steps(&mut sim, 3);
    assert!(rests(&sim, hound), "fixture: the hound still sleeps");
    assert_eq!(fear(&sim, bold), 0.0, "fixture: the second colonist is unafraid");
    assert_eq!(designation(&sim, h).status, Status::Claimed(bold), "the open hunt is taken by a colonist whose allowance covers it");
}

/// **Requirement 1, awake and out of sense.** The hound is awake (all hours) 12 m behind a colonist
/// facing away (sight is forward, hearing and smell reach less far), so the colonist neither
/// flees nor fears; the normal hunt on it is still refused for danger.
#[test]
fn an_awake_unsensed_predator_hunt_is_refused_for_danger() {
    let s = Scene { width: 128, hound_x: 54, hound_awake: true, heading_rad: -std::f64::consts::FRAC_PI_2, ..Scene::default() };
    let Built { mut sim, me, hound, .. } = build(s);
    let h = hunt(&mut sim, hound, NORMAL);
    steps(&mut sim, 3);
    assert!(!rests(&sim, hound), "fixture: the hound is awake");
    assert_eq!(fear(&sim, me), 0.0, "fixture: the colonist does not sense it as a threat");
    assert_eq!(refusals(&sim, h), vec![(me, Refuse::Danger)]);
    assert_eq!(works(&sim, me), None);
}

/// **Requirement 2.** A hunt on a grazer (no hunter table) is taken at normal dots with no
/// refusal, while the sleeping predator lies 2.5 m away.
#[test]
fn a_hunt_on_a_body_that_does_not_hunt_colonists_is_taken_at_normal_dots() {
    let Built { mut sim, me, hound, grazer } = build(Scene::default());
    let h = hunt(&mut sim, grazer, NORMAL);
    steps(&mut sim, 3);
    assert!(rests(&sim, hound) && rests(&sim, grazer), "fixture: both sleep");
    assert_eq!(fear(&sim, me), 0.0);
    assert_eq!(works(&sim, me), Some(h));
    assert!(refusals(&sim, h).is_empty());
}

/// **The relation is the config's data, not a species.** With colonists struck off the hound's
/// prey list, the normal hunt on the sleeping hound is taken; with the grazer's lineage given a
/// hunter table that lists colonists, the normal hunt on the sleeping grazer is refused for
/// danger.
#[test]
fn the_danger_follows_the_configured_predation_relation() {
    let Built { mut sim, me, hound, .. } = build(Scene { hound_hunts_colonists: false, ..Scene::default() });
    let h = hunt(&mut sim, hound, NORMAL);
    steps(&mut sim, 3);
    assert!(rests(&sim, hound), "fixture: the hound sleeps");
    assert_eq!(fear(&sim, me), 0.0);
    assert_eq!(works(&sim, me), Some(h), "a hound that does not hunt colonists is ordinary quarry");
    assert!(refusals(&sim, h).is_empty());

    let Built { mut sim, me, grazer, .. } = build(Scene { grazer_hunts_colonists: true, ..Scene::default() });
    let h = hunt(&mut sim, grazer, NORMAL);
    steps(&mut sim, 3);
    assert!(rests(&sim, grazer), "fixture: the grazer sleeps");
    assert_eq!(fear(&sim, me), 0.0);
    assert_eq!(refusals(&sim, h), vec![(me, Refuse::Danger)], "a grazer whose lineage hunts colonists is danger");
    assert_eq!(works(&sim, me), None);
}

/// **Requirement 4.** For each dot level and each bold score (−1, 0, +1), a fresh scene with a
/// hunt on the sleeping hound: the colonist takes it exactly where the hand-worked allowance
/// covers danger 1 (module docs: never when shy, dots 5 when neutral, dots 4–5 when bold), and
/// every refusal is for danger. So taking is monotone in dots and in boldness.
#[test]
fn dots_and_boldness_buy_the_danger_allowance() {
    let mut table = Vec::new();
    for bold in [-1.0, 0.0, 1.0] {
        for dots in 1..=LEVELS {
            let Built { mut sim, me, hound, .. } = build(Scene { bold, ..Scene::default() });
            let h = hunt(&mut sim, hound, dots);
            steps(&mut sim, 3);
            assert!(rests(&sim, hound), "fixture: the hound sleeps (bold {bold}, dots {dots})");
            assert_eq!(fear(&sim, me), 0.0);
            let taken = works(&sim, me) == Some(h);
            if !taken {
                assert_eq!(refusals(&sim, h), vec![(me, Refuse::Danger)], "bold {bold}, dots {dots}: refused for danger");
            }
            table.push(((bold * 2.0) as i32, dots, taken));
        }
    }
    let took = |b: i32| table.iter().filter(|r| r.0 == b && r.2).map(|r| r.1).collect::<Vec<_>>();
    assert_eq!(took(-2), Vec::<u8>::new(), "shy: 0.625 at most, never covers danger 1");
    assert_eq!(took(0), vec![5], "neutral: 1.25 at dots 5 only");
    assert_eq!(took(2), vec![4, 5], "bold: 1.125 at dots 4, 1.875 at dots 5");
}
