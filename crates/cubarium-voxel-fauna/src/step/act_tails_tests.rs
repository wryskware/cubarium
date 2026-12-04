//! **ACT-TAILS: the feeding tails' searches move to the parallel pass, the world does not
//! change.** A walker's bite and a flyer's sip are searched in the motion pass on the plants
//! as the act began; the serial pass takes a plan only when the plants' change list says
//! nothing the search read has moved since, and otherwise searches again as before
//! ([`super::Fresh`]).
//!
//! The law: the world stepped with plans is the world stepped without them, at one thread and
//! at four. The scene crowds eaters on shared stocks (several shredders on one litter pile,
//! grazers at one stand cluster, capgnawers at glowcaps, bellwings at one flowering vine), so
//! that later bodies' plans go stale through earlier bodies' takes; both kinds of turn are
//! required to happen, so a law that held only because nothing was planned, or nothing went
//! stale, fails. Inside the act a debug assertion also checks every plan that is taken against
//! the serial search made at its turn.

use std::cell::Cell;

/// The independent pass's law tests (and its fragmenting counter).
#[path = "act_tails_law.rs"]
pub(super) mod law;

/// BELLWING-T1's independent tests (a child here for the plan counter).
#[path = "bellwing_t1_indep_tests.rs"]
mod bellwing_t1_indep;

use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Site, Species, SpurPhase, VineSeed,
};

thread_local! {
    /// The act makes no plans: every tail searches serially, as before ACT-TAILS.
    pub(super) static PLAN_OFF: Cell<bool> = const { Cell::new(false) };
    /// Plans taken and plans found stale, on this thread.
    static TURNS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// One serial turn with a plan: taken (`true`) or stale.
pub(super) fn count(taken: bool) {
    TURNS.with(|t| {
        let (a, b) = t.get();
        t.set(if taken { (a + 1, b) } else { (a, b + 1) });
    });
}

const W: u32 = 24;
const D: u32 = 12;
const H: u32 = 16;
const V: f64 = 0.25;
const SURFACE: u32 = 3;
const WALL_X: u32 = 19;

/// A plain with a vine wall in flower, a cluster of bloomcrowns, a few glowcaps and a litter
/// pile, and hungry eaters crowded on each.
fn scene() -> (World, Flora, Fauna) {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed: 5,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in SURFACE + 1..=SURFACE + 6 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    let s = SURFACE;
    let mut flora = Flora::new(FloraConfig::default());
    // The vine wall, every face in flower with a little nectar, so a sip drains it.
    let first = Face::new(WALL_X, s + 1, 0, FaceDir::NegX);
    let vine = flora
        .seed_vine(&world, VineSeed { root: Site { x: WALL_X - 1, y: s, z: 0 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine");
    let mut faces = vec![first];
    for z in 0..D {
        for y in s + 1..=s + 6 {
            let f = Face::new(WALL_X, y, z, FaceDir::NegX);
            if f != first && flora.cover_face(&world, vine, f, 1.0) {
                faces.push(f);
            }
        }
    }
    for &f in &faces {
        assert!(flora.set_spur(f, SpurPhase::Flower, 2e-4), "fixture: a flower");
    }
    // Bloomcrowns for the grazers and glowcaps for the capgnawers (a seed refreshes the
    // crowns, so the plants' change list runs from here).
    for (x, z) in [(3, 2), (4, 3), (3, 4), (5, 2)] {
        let wood = flora.config().species(Species::Bloomcrown).wood_max * 0.7;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Bloomcrown, wood }), "fixture: bloomcrown");
    }
    for (x, z) in [(10, 2), (11, 3), (10, 4)] {
        let wood = flora.config().species(Species::Glowcap).wood_max * 0.7;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Glowcap, wood }), "fixture: glowcap");
    }
    // The litter pile, so shredders on it stop to feed and share its faces.
    for x in 4..8u32 {
        for z in 7..10u32 {
            let organic = 0.3;
            let deposit = Deposit { kind: DepositKind::Litter, organic, mineral: 0.02 * organic, energy: 2.0 * organic };
            assert!(flora.deposit(Site { x, y: s, z }, deposit), "fixture: litter");
        }
    }
    let mut config = FaunaConfig::default();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    let mut fauna = Fauna::new(config);
    let hungry = StartingStores { body: 0.8, reserve: 0.2 };
    let mut put = |f: Founder, x: i64, z: u32, heading: f64| {
        // A flyer is introduced with full stores (as the parallel-stage scene's are).
        let stores = if f == Founder::Bellwing { StartingStores { body: 1.0, reserve: 1.0 } } else { hungry };
        assert!(
            fauna.apply(&world, Command::IntroduceFounder { x, z, founder: f, stores, heading_rad: heading }),
            "fixture: introduce {}",
            f.name()
        );
    };
    for k in 0..8u32 {
        put(Founder::Blind, 4 + i64::from(k % 4), 7 + k % 3, 0.7 * f64::from(k));
    }
    for k in 0..5u32 {
        put(Founder::Browser, 3 + i64::from(k % 3), 2 + k % 3, 1.1 * f64::from(k));
    }
    for k in 0..4u32 {
        put(Founder::Capgnawer, 10 + i64::from(k % 2), 2 + k % 3, 0.9 * f64::from(k));
    }
    for k in 0..10u32 {
        put(Founder::Bellwing, i64::from(WALL_X) - 4 - i64::from(k % 3), 2 + k % (D - 4), 0.0);
    }
    // The bellwings perched against the wall, their mouths within reach of its flowers.
    let bw: Vec<u64> = fauna.animals().iter().filter(|a| a.founder == Some(Founder::Bellwing)).map(|a| a.id).collect();
    for id in bw {
        let mut a = fauna.body_mut(id);
        a.site.x = WALL_X - 1;
        a.pose.x = (f64::from(WALL_X) - 0.5) * V;
        let site = a.site;
        crate::flight::perch_on_face(&mut a, site);
    }
    let teachers = fauna.config.teachers;
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    for (id, f) in ids {
        assert!(fauna.set_controller(id, crate::heuristic(f, teachers)));
    }
    (world, flora, fauna)
}

/// The plant layer's whole state as text: the stands, the ground and the covered faces.
fn plants(flora: &Flora) -> String {
    let fv = flora.view();
    format!("{:?} {:?} {:?}", fv.stands, fv.ground, fv.cover.faces())
}

/// Step `ticks` ticks at `threads` with plans on or off; the animal layer's save and the plant
/// layer's state after each, and the plans taken and found stale.
fn run(ticks: u32, threads: usize, plans: bool) -> (Vec<(Vec<u8>, String)>, (u64, u64)) {
    let (world, mut flora, mut fauna) = scene();
    PLAN_OFF.with(|c| c.set(!plans));
    TURNS.with(|t| t.set((0, 0)));
    let mut out = Vec::new();
    for _ in 0..ticks {
        fauna.step_with(&world, &mut flora, threads);
        out.push((fauna.save(), plants(&flora)));
    }
    PLAN_OFF.with(|c| c.set(false));
    (out, TURNS.with(|t| t.get()))
}

/// **Planned tails step to the world the serial tails step to**, tick by tick, at one thread
/// and at four, and the plans were both taken and found stale (not vacuous).
#[test]
fn planned_feeding_tails_step_to_the_serial_world() {
    let ticks = 60;
    let (serial, off) = run(ticks, 4, false);
    assert_eq!(off, (0, 0), "plans off: the act made none");
    for threads in [1, 4] {
        let (planned, (taken, stale)) = run(ticks, threads, true);
        for (t, (a, b)) in serial.iter().zip(&planned).enumerate() {
            assert!(a.0 == b.0, "tick {t}, {threads} threads: the animal layer differs with plans");
            assert_eq!(a.1, b.1, "tick {t}, {threads} threads: the plant layer differs with plans");
        }
        assert!(taken > 0, "{threads} threads: no plan was taken");
        assert!(stale > 0, "{threads} threads: no plan went stale, so the stale path is untested");
    }
    // The eaters ate: the scene exercised the takes it was built for.
    let (world, mut flora, mut fauna) = scene();
    let litter0: f64 = flora.view().ground.iter().map(|g| g.litter).sum();
    for _ in 0..ticks {
        fauna.step_with(&world, &mut flora, 4);
    }
    let litter1: f64 = flora.view().ground.iter().map(|g| g.litter).sum();
    assert!(litter1 < litter0, "no shredder ate the litter");
    let l = &fauna.view().ledger;
    assert!(l.bites_by_founder_food[Founder::Bellwing.index()][crate::Food::Nectar.index()] > 0, "no bellwing sipped");
}
