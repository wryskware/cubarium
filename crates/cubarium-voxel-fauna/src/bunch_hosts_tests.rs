//! **BUNCH-FIX: every leafy vine is a larvae host, bunch or no bunch** (2026-12-07). The tree
//! check reads a vine at its bunches (FRUIT-BUNCH, to test fewer faces), but larvae are a
//! vine's, not its bunches': a vine whose blooms' bunches all hang on another vine's faces
//! must still be offered to a seedporter looking for larvae.
//!
//! The wall is a rock wall at `x = 6` across a 16-deep world; vine A owns one column
//! (`y = 3..=10`) that holds no bunch, vine B every column past it, in blooms of about 30
//! faces with bunches in squares of 4, so A's faces share blooms with B's and their bunches
//! are B's. A cohort of larvae lives on A. Every knob read is set here.

use super::*;
use crate::larva::{Cohort, LarvaHost};
use crate::{Command, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, VineId, VineSeed};

const DEPTH: u32 = 16;

fn wf(y: u32, z: u32) -> Face {
    Face::new(6, y, z, FaceDir::NegX)
}

/// The wall with A on column `col` and B past it, the layer indexed (one plant step).
fn wall(col: u32) -> (World, Flora, VineId, VineId) {
    let mut world = World::empty(VoxelConfig {
        width: 16,
        height: 20,
        depth: DEPTH,
        voxel_m: 0.25,
        seed: 5,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..16 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=12 {
            world.apply(WorldCommand::SetMaterial { x: 6, y, z, material: Material::Rock });
        }
    }
    let mut c = FloraConfig { decomposition: 0.0, wood_decomposition: 0.0, carrion_decomposition: 0.0, ..FloraConfig::default() };
    c.step_every = 1;
    let v = &mut c.latticevine;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.transpiration_m3_per_s = 0.0;
    v.spur_share = 0.0;
    v.faces_per_bloom = 30.0;
    v.bloom_span_m = 4.0;
    v.bunch_square = 4;
    let mut flora = Flora::new(c);
    let seed = |flora: &mut Flora, z: u32| {
        flora.seed_vine(&world, VineSeed { root: Site { x: 5, y: 2, z }, first: wf(3, z), reserve: 1.0, lineage: None }).expect("fixture: the vine roots")
    };
    let a = seed(&mut flora, col);
    for y in 4..=10 {
        assert!(flora.cover_face(&world, a, wf(y, col), 1.0), "fixture: A covers its column");
    }
    let b = seed(&mut flora, col + 1);
    for z in col + 1..DEPTH {
        for y in 3..=10 {
            if (y, z) != (3, col + 1) {
                assert!(flora.cover_face(&world, b, wf(y, z), 1.0), "fixture: B covers {:?}", wf(y, z));
            }
        }
    }
    flora.step(&mut world);
    (world, flora, a, b)
}

/// Whether any face of vine `id` holds a bunch, and whether any of its faces shares a bloom
/// with the other vine's.
fn layout(flora: &Flora, id: VineId) -> (bool, bool) {
    let c = &flora.view().cover;
    let mine: Vec<Face> = c.faces_of(id).into_iter().map(|cf| cf.face).collect();
    let bunch = mine.iter().any(|&f| c.slot(f).is_some_and(|s| c.is_bunch(s)));
    let names: std::collections::BTreeSet<Face> = mine.iter().map(|&f| c.bloom_of(f)).collect();
    let mixed = c.vines().iter().filter(|v| v.id != id).flat_map(|v| c.faces_of(v.id)).any(|cf| names.contains(&c.bloom_of(cf.face)));
    (bunch, mixed)
}

/// **A vine with larvae and no bunch of its own is offered as a host.** A seedporter on the
/// ground in front of A's column, its search reaching the whole wall: the hosts on offer
/// include B (it holds bunches) and A (it holds none, but holds larvae and leaves).
/// Distinguishes a host search that reads only bunch faces.
#[test]
fn a_vine_without_a_bunch_of_its_own_is_still_a_larvae_host() {
    let col = (1..DEPTH - 4)
        .find(|&z| {
            let (_, flora, a, _) = wall(z);
            layout(&flora, a) == (false, true)
        })
        .expect("fixture: a column holding no bunch whose blooms are shared with B");
    let (world, flora, a, b) = wall(col);
    // The test gives the bellwing its larvae itself: no lineage lays them by default.
    let mut config = FaunaConfig::default();
    config.founders[Founder::Bellwing.index()].larva = Some(crate::larva::Larva::BELLWING);
    let mut fauna = Fauna::new(config);
    let phys = *fauna.config.founder(Founder::Seedporter);
    assert!(crate::treecheck::seeks_larvae(&fauna, &phys), "fixture: the seedporter looks for larvae");
    let sc = fauna.config().founder(Founder::Bellwing).core;
    let organic = 10.0 * sc.reproduction.egg_organic;
    let cohort = Cohort {
        count: 10.0,
        organic,
        mineral: sc.n_tissue * organic,
        energy: sc.energy_density * organic,
        age_s: sc.reproduction.incubation_s + 1.0,
        unfed_s: 0.0,
        mother: None,
        dose: 0.0,
    };
    fauna.introduce_larvae_on(&flora, Founder::Bellwing, LarvaHost::Vine(a), Site { x: 5, y: 2, z: col }, Some(wf(5, col)), cohort);
    assert!(
        fauna.apply(&world, Command::IntroduceFounder { x: 3, z: col, founder: Founder::Seedporter, stores: StartingStores::HUNGRY, heading_rad: std::f64::consts::FRAC_PI_2 }),
        "fixture: the seedporter"
    );
    let me = *fauna.animals().last().expect("the seedporter");
    let (view, fv) = (world.view(), flora.view());
    let see = fauna.see();
    let hosts: Vec<LarvaHost> = vine_hosts_from(&see, &view, &fv, &me, &phys, 9.0, None).into_iter().map(|h| h.1).collect();
    assert!(hosts.contains(&LarvaHost::Vine(b)), "fixture: B (holding bunches) is offered: {hosts:?}");
    assert!(hosts.contains(&LarvaHost::Vine(a)), "A, with larvae and no bunch of its own, is offered: {hosts:?}");
}
