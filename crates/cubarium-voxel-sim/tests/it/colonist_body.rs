//! COLONIST-BODY (implementer's checks; `design/colony-sim-roadmap-2026-10-19.md` §5 P0): the
//! colonist lineage is placed only by a god tool, and every such placement is a member of the
//! colony. `Sim::spawn_colonist` places a grown colonist with the colony's components; the
//! edit API's place and populate of the lineage do the same, and of any other lineage do not;
//! a refused spawn changes nothing; a spawned colonist saves and loads with its components.
//! Tiny flat worlds.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{Job, PLACEHOLDER_COLONY, colonist, colonists};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Founder, Placed};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;

fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 12,
        depth: d,
        voxel_m: 0.25,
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

/// An empty plain: no animals, the default tables.
fn sim() -> Sim {
    let fauna = Fauna::new(FaunaConfig::default());
    Sim::new(flat_world(32, 12), Flora::new(FloraConfig::default()), fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn founder_of(sim: &Sim, id: u64) -> Option<Founder> {
    sim.fauna().view().animals.iter().find(|a| a.id == id).and_then(|a| a.founder)
}

/// **The spawn places a grown colonist in the colony**: a body of the colonist lineage at the
/// face asked, an adult (at least its birth body), with a reserve and a stomach, a member of
/// the placeholder colony on no job.
#[test]
fn spawn_colonist_places_a_grown_colonist_in_the_colony() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist on open ground");
    assert_eq!(founder_of(&sim, id), Some(Founder::Colonist));
    let a = *sim.fauna().view().animals.iter().find(|a| a.id == id).unwrap();
    let core = sim.fauna().config().founder(Founder::Colonist).core;
    assert!(a.body >= core.birth_body, "grown: body {} against birth body {}", a.body, core.birth_body);
    assert!(a.reserve > 0.0, "it arrives with a reserve");
    assert!(a.stomach.pools.iter().any(|p| p.organic > 0.0), "and a stomach");
    assert_eq!((a.site.x, a.site.z), (6, 6), "at the face asked");
    let (c, job, _, _) = colonist(sim.fauna(), id).expect("the colony's components");
    assert_eq!(c.colony, PLACEHOLDER_COLONY);
    assert_eq!(job, Job::idle());
    // A second spawn is a second member.
    let two = sim.spawn_colonist(At::Face { x: 12, y: SUPPORT_Y, z: 6 }, 0.0).unwrap();
    let mut members: Vec<u64> = colonists(sim.fauna()).iter().map(|c| c.0).collect();
    members.sort_unstable();
    assert_eq!(members, vec![id, two]);
    // And it lives on through ticks as a body of its lineage.
    for _ in 0..20 {
        sim.step();
    }
    assert_eq!(founder_of(&sim, id), Some(Founder::Colonist), "still standing after 20 ticks");
    assert!(colonist(sim.fauna(), id).is_some());
}

/// **No colonist outside the colony**: the edit API's place and populate of the colonist
/// lineage attach the colony's components; a frondgrazer placed the same way gets none.
#[test]
fn every_placed_colonist_joins_the_colony_and_no_other_lineage_does() {
    let mut sim = sim();
    let placed = sim.edit(|e| e.place_animal(Founder::Colonist, At::Column { x: 4, z: 3 }, BodySpec::default())).unwrap();
    let Placed::Body { id: placed_id, .. } = placed else { panic!("a body: {placed:?}") };
    assert!(colonist(sim.fauna(), placed_id).is_some(), "a placed colonist is a member");
    let grazer = sim.edit(|e| e.place_animal(Founder::Browser, At::Column { x: 20, z: 3 }, BodySpec::default())).unwrap();
    let Placed::Body { id: grazer_id, .. } = grazer else { panic!("a body: {grazer:?}") };
    assert!(colonist(sim.fauna(), grazer_id).is_none(), "a grazer is not a colonist");
    let populated = sim.edit(|e| e.populate(Founder::Colonist, 3, 7, None, BodySpec::default()));
    assert_eq!(populated.placed.len(), 3, "three placed: {:?}", populated.shortfall);
    for p in &populated.placed {
        let Placed::Body { id, .. } = *p else { panic!("a body: {p:?}") };
        assert_eq!(founder_of(&sim, id), Some(Founder::Colonist));
        assert!(colonist(sim.fauna(), id).is_some(), "a populated colonist is a member");
    }
    assert_eq!(colonists(sim.fauna()).len(), 4);
}

/// **A refused spawn changes nothing**: a face with no support under it is refused, and the
/// fauna layer saves the same bytes it did before.
#[test]
fn a_refused_spawn_changes_nothing() {
    let mut sim = sim();
    sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).unwrap();
    let before = sim.fauna().save();
    assert!(sim.spawn_colonist(At::Face { x: 10, y: SUPPORT_Y + 4, z: 6 }, 0.0).is_err(), "no support in the air");
    assert!(sim.spawn_colonist(At::Face { x: 10, y: SUPPORT_Y, z: 99 }, 0.0).is_err(), "off the world");
    assert_eq!(sim.fauna().save(), before, "nothing changed");
}

/// **A spawned colonist saves and loads**: after some ticks, the save decodes to a world whose
/// colonist is the same body of the same lineage, with the same colony components.
#[test]
fn a_spawned_colonist_saves_and_loads() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 1.0).unwrap();
    for _ in 0..10 {
        sim.step();
    }
    let saved = sim.fauna().save();
    let (world, flora, fauna) = cubarium_voxel_sim::saved::decode(
        &sim.world().save(),
        &cubarium_voxel_flora::snapshot::encode(sim.flora()),
        &saved,
        &[],
    )
    .expect("the save loads");
    let loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    assert_eq!(founder_of(&loaded, id), Some(Founder::Colonist));
    assert_eq!(colonist(loaded.fauna(), id), colonist(sim.fauna(), id));
    let (a, b) = (
        *sim.fauna().view().animals.iter().find(|a| a.id == id).unwrap(),
        *loaded.fauna().view().animals.iter().find(|a| a.id == id).unwrap(),
    );
    assert_eq!((a.body, a.reserve, a.pose), (b.body, b.reserve, b.pose), "the same body");
    assert_eq!(loaded.fauna().save(), saved, "the loaded layer saves the same bytes");
}

/// **The ambient world founds none**: the lineage's founding count is zero, so only a god
/// tool places a colonist (brief: not founded in the ambient world by default).
#[test]
fn the_ambient_world_founds_no_colonist() {
    assert_eq!(FaunaConfig::default().founder_counts()[Founder::Colonist.index()], 0);
}
