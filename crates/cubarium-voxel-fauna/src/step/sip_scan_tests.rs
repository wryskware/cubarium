//! **BELLWING-T1: one reading of the plants per attempted sip.** A planned sip searched the
//! reach index's columns for its candidates, read the vine patch for its stock and again for
//! the flowers it draws on, then walked a larger rectangle of columns and read the patch a
//! third time for its guard. [`super::sip_plan`] walks the guard's columns once, taking the
//! candidates from the ones the search covers, and reads the patch once.
//!
//! The laws: the planned answer (winner, stock, bite, flowers, ledger kind) and guard are the
//! unfused search's and [`super::Region::reach`]'s, for every mouth swept over each scene (the
//! act's own test oracle also asserts this for every plan it makes, in every test); stepping
//! with plans is stepping without them (animals, plants, books), at one thread and at four;
//! and the work falls (reach-index columns and patch scans, counted). Scenes: an understorey
//! bloomcrown (beneath a sward) beside a vine wall, swept through the distance where the
//! crown and the vine tie; an empty mouth at the world's seams, on a torus and on a ring; two
//! mouths on different faces of one bloom, drawing on one pool. A child of `act`.

use std::cell::Cell;

use super::tails_tests::PLAN_OFF;
use super::{Region, SipFound, sip_plan, sip_search, sip_search_unfused};
use crate::flight::{Shape, sip_work};
use crate::{Animal, Command, Fauna, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, Face, FaceDir, FaceLayer, Flora, FloraConfig, Site, Species, SpurPhase, VineSeed,
};

const BW: Founder = Founder::Bellwing;
const W: u32 = 24;
const D: u32 = 12;
const H: u32 = 16;
const V: f64 = 0.25;
const S: u32 = 3;
const WALL_X: u32 = 12;
/// The sward (and the bloomcrown beneath it) on the column beside the wall.
const STAND_Z: u32 = 5;

thread_local! {
    /// Planned sips on this thread (counted by the act's oracle through [`planned`]).
    static PLANNED: Cell<u64> = const { Cell::new(0) };
}

/// The act's oracle: one sip planned.
pub(super) fn planned() {
    PLANNED.with(|p| p.set(p.get() + 1));
}

fn world_on(topology: Topology, wall: bool) -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        topology,
        seed: 3,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=S {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        if wall {
            for y in S + 1..=S + 6 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
            }
        }
    }
    world
}

/// The vine over the wall's west faces, rows `S+1..=S+4`, z `z0..z1`, every face in flower
/// holding `nectar`; the plants stepped once so the blooms are indexed.
fn vine(world: &mut World, flora: &mut Flora, z0: u32, z1: u32, nectar: f64) -> Vec<Face> {
    let first = Face::new(WALL_X, S + 1, z0, FaceDir::NegX);
    let id = flora
        .seed_vine(world, VineSeed { root: Site { x: WALL_X - 1, y: S, z: z0 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine");
    let mut faces = vec![first];
    for z in z0..z1 {
        for y in S + 1..=S + 4 {
            let f = Face::new(WALL_X, y, z, FaceDir::NegX);
            if f != first && flora.cover_face(world, id, f, 1.0) {
                faces.push(f);
            }
        }
    }
    for &f in &faces {
        assert!(flora.set_spur(f, SpurPhase::Flower, nectar), "fixture: a flower");
    }
    flora.step(world);
    let fv = flora.view();
    for &f in &faces {
        let cf = fv.cover.face(f).expect("fixture: covered");
        assert!(cf.spur == SpurPhase::Flower && cf.nectar > 0.0, "fixture: {f:?} in flower with nectar");
    }
    faces
}

/// The corner: a sward on the column beside the wall with a flowering bloomcrown beneath it,
/// and the vine in flower over the wall. `(world, plants, the bloomcrown's site, its crown
/// top in metres, the vine's faces)`.
fn corner(topology: Topology) -> (World, Flora, Site, f64, Vec<Face>) {
    let mut world = world_on(topology, true);
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    let x = i64::from(WALL_X) - 1;
    let wood = flora.config().species(Species::Springturf).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x, z: STAND_Z, species: Species::Springturf, wood }));
    let site = Site { x: WALL_X - 1, y: S, z: STAND_Z };
    let wood = 0.23 * flora.config().species(Species::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::SeedBeneath { site, species: Species::Bloomcrown, wood }));
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let faces = vine(&mut world, &mut flora, STAND_Z - 3, STAND_Z + 3, 2e-4);
    let top = {
        let v = flora.view();
        let under = v.stand_in(site, FaceLayer::Under).expect("fixture: the bloomcrown beneath the sward");
        assert_eq!(under.species, Species::Bloomcrown);
        assert!(under.nectar > 0.0, "fixture: the bloomcrown holds nectar");
        let head = v.profile_layers(under).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("a head");
        (head + 1) as f64 * V
    };
    (world, flora, site, top, faces)
}

/// A hungry bellwing (its latch on) whose mouth is at `p`.
fn mouth_at(fauna: &mut Fauna, world: &World, p: (f64, f64, f64)) -> Animal {
    if fauna.animals().is_empty() {
        assert!(fauna.apply(
            world,
            Command::IntroduceAloft { pose: Pose { x: 1.0, z: 1.0, heading_rad: 0.0, y_m: 2.0 }, founder: BW, stores: StartingStores::FULL },
        ));
    }
    let mut a = fauna.animals()[0];
    let h = shape(fauna, &a).h;
    a.pose = Pose { x: p.0, z: p.2, heading_rad: 0.0, y_m: p.1 - 0.5 * h };
    a.eating = true;
    a
}

fn shape(fauna: &Fauna, a: &Animal) -> Shape {
    let phys = fauna.config().founder(BW);
    Shape::of(phys, &phys.flight.expect("a flyer"), a.body)
}

/// The work counted: `(reach-index columns, patch scans, patch cells)`.
type Work = (u64, u64, u64);

fn add(a: Work, b: Work) -> Work {
    (a.0 + b.0, a.1 + b.1, a.2 + b.2)
}

/// One mouth: the plan against the unfused search and [`Region::reach`], and each one's work.
fn one(fauna: &Fauna, world: &World, flora: &Flora, a: &Animal) -> (SipFound, Work, Work) {
    let (view, fv) = (world.view(), flora.view());
    let phys = fauna.config().founder(BW);
    let manifest = fauna.config().manifest(BW);
    let sh = shape(fauna, a);
    sip_work::take();
    let (found, region) = sip_plan(&fv, &view, a, &manifest, phys, sh, 1.0);
    let after = sip_work::take();
    let unfused = sip_search_unfused(&fv, &view, a, &manifest, phys, sh, 1.0);
    let guard = match unfused {
        SipFound::NotEating => Region::none(),
        _ => Region::reach(&fv, &view, crate::flight::mouth_point(a, sh), sh.r + phys.body_at(a.body).mouth_reach_m),
    };
    let before = sip_work::take();
    assert_eq!(found, unfused, "mouth at {:?}", crate::flight::mouth_point(a, sh));
    assert_eq!(region, guard, "mouth at {:?}", crate::flight::mouth_point(a, sh));
    // The live (serial) search reads the patch once too, and answers the same.
    assert_eq!(sip_search(&fv, &view, a, &manifest, phys, sh, 1.0), unfused);
    sip_work::take();
    (found, before, after)
}

/// How the answers fell: `(misses, stands beneath a sward, vine sips drawing on flowers)`.
#[derive(Debug, Default)]
struct Tally {
    miss: u32,
    under: u32,
    vine: u32,
    before: Work,
    after: Work,
    mouths: u64,
}

impl Tally {
    fn add(&mut self, found: &SipFound, before: Work, after: Work) {
        match found {
            SipFound::Miss => self.miss += 1,
            SipFound::Found(s) => match s.bloom {
                crate::Bloom::Stand(_) if s.place == FaceLayer::Under => self.under += 1,
                crate::Bloom::Vine(_) if !s.sipped.is_empty() => self.vine += 1,
                _ => {}
            },
            SipFound::NotEating => {}
        }
        self.before = add(self.before, before);
        self.after = add(self.after, after);
        self.mouths += 1;
    }
}

/// The corner swept: mouths over the bloomcrown's head and up to the wall, at heights from
/// under the head to above it, along the stand's row and the rows beside it.
#[test]
fn the_planned_sip_at_an_understorey_crown_beside_a_vine_is_the_search_it_replaced() {
    for topology in [Topology::Ring, Topology::Torus] {
        let (world, flora, _, top, _) = corner(topology);
        let mut fauna = Fauna::new(FaunaConfig::default());
        let mut t = Tally::default();
        let wall_m = f64::from(WALL_X) * V;
        for i in 0..24 {
            let x = wall_m - 1.2 * V + f64::from(i) * 0.05 * V;
            for j in 0..12 {
                let y = top - 0.5 * V + f64::from(j) * 0.1 * V;
                for dz in [-1.0, -0.3, 0.0, 0.5, 1.5] {
                    let z = (f64::from(STAND_Z) + 0.5 + dz) * V;
                    let a = mouth_at(&mut fauna, &world, (x.min(wall_m - 1e-3), y, z));
                    let (found, before, after) = one(&fauna, &world, &flora, &a);
                    t.add(&found, before, after);
                }
            }
        }
        eprintln!("BELLWING-T1 corner ({topology:?}): {t:?}");
        assert!(t.miss > 0 && t.under > 0 && t.vine > 0, "the sweep reaches the crown, the vine and neither: {t:?}");
        assert!(t.after.0 < t.before.0, "fewer reach-index columns: {t:?}");
        assert!(t.after.1 <= t.mouths && t.after.1 < t.before.1, "at most one patch scan a mouth: {t:?}");
        assert!(t.after.2 < t.before.2, "fewer patch cells: {t:?}");
    }
}

/// The tie itself, read at the flight level where the mouth's point is exact: a mouth as far
/// above the bloomcrown's head as it is in front of the vine's face. The crown wins (a stand
/// wins a tie), in the one-read search as in the old.
#[test]
fn at_an_exact_tie_the_crown_wins_in_both_searches() {
    let (world, flora, site, top, _) = corner(Topology::Ring);
    let (view, fv) = (world.view(), flora.view());
    let reach = {
        let fauna = Fauna::new(FaunaConfig::default());
        let phys = fauna.config().founder(BW);
        let sh = Shape::of(phys, &phys.flight.expect("a flyer"), 1.0);
        sh.r + phys.body_at(1.0).mouth_reach_m
    };
    let delta = 0.03125;
    assert!(delta < reach, "fixture: the tie within reach ({reach})");
    let p = (f64::from(WALL_X) * V - delta, top + delta, (f64::from(STAND_Z) + 0.5) * V);
    let old = crate::flight::sip_in_reach_unfused(&view, &fv, p, reach);
    let scan = crate::flight::sip_scan(&view, &fv, p, reach, crate::flight::bloom_candidates(&view, &fv, p, reach).as_deref());
    assert_eq!(scan.found, old);
    assert_eq!(old.map(|(b, _, place)| (b, place)), Some((crate::Bloom::Stand(site), FaceLayer::Under)), "the crown wins the tie");
    assert!(!scan.patch.is_empty() && !scan.flowers.is_empty(), "the vine was in reach too");
}

/// Empty mouths at the world's seams (`x` round the ring; `z` round a torus, at a ring's
/// wall): a miss, the guard spanning the seam, and the same answer as before.
#[test]
fn an_empty_mouth_at_a_seam_misses_with_the_guard_it_had() {
    for topology in [Topology::Ring, Topology::Torus] {
        let mut world = world_on(topology, true);
        let mut flora = Flora::new(FloraConfig::default());
        // A vine far from the seams, so the patch is not empty everywhere.
        vine(&mut world, &mut flora, 4, 8, 2e-4);
        let mut fauna = Fauna::new(FaunaConfig::default());
        let mut t = Tally::default();
        let (wm, dm) = (f64::from(W) * V, f64::from(D) * V);
        for x in [0.0, 1e-3, 0.5 * V, wm - 1e-3, wm - 0.5 * V] {
            for z in [1e-3, 0.5 * V, dm - 1e-3, 0.5 * dm] {
                let a = mouth_at(&mut fauna, &world, (x, (f64::from(S) + 1.5) * V, z));
                let (found, before, after) = one(&fauna, &world, &flora, &a);
                assert_eq!(found, SipFound::Miss, "nothing at the seam");
                t.add(&found, before, after);
            }
        }
        eprintln!("BELLWING-T1 seams ({topology:?}): {t:?}");
        assert!(t.after.0 < t.before.0 && t.after.1 < t.before.1, "{t:?}");
    }
}

/// The scenes stepped with plans and without, at one thread and four: two hungry bellwings
/// at different faces of one bloom (each sip draws on the whole pool, so the second's plan
/// goes stale), and one at the understorey crown beside the vine. Every layer the same each
/// tick; sips happen; plans are made.
#[test]
fn stepped_with_one_read_plans_the_world_is_the_serial_world() {
    let scene = || {
        let (world, flora, _, top, _) = corner(Topology::Ring);
        let mut config = FaunaConfig::default();
        config.founders[BW.index()].active = crate::Activity::Always;
        let mut fauna = Fauna::new(config);
        let teachers = fauna.config().teachers;
        // Two mouths on one bloom's faces (rows apart), one over the crown: each tried a
        // little further out until the body fits in the air there.
        for (x, y, z) in [
            (f64::from(WALL_X) * V, (f64::from(S) + 2.5) * V, (f64::from(STAND_Z) - 1.5) * V),
            (f64::from(WALL_X) * V, (f64::from(S) + 3.5) * V, (f64::from(STAND_Z) + 2.5) * V),
            ((f64::from(WALL_X) - 0.5) * V, top, (f64::from(STAND_Z) + 0.5) * V),
        ] {
            let fits = (1..=40).any(|k| {
                let out = 0.01 * f64::from(k);
                let (x, y) = if y == top { (x - out, y + 0.5 * out) } else { (x - out, y) };
                fauna.apply(&world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: 0.0, y_m: y }, founder: BW, stores: StartingStores::HUNGRY })
            });
            assert!(fits, "fixture: a bellwing near ({x}, {y}, {z})");
            let id = fauna.view().ledger.births - 1;
            assert!(fauna.set_controller(id, crate::heuristic(BW, teachers)));
            fauna.body_mut(id).eating = true;
        }
        (world, flora, fauna)
    };
    let run = |threads: usize, plans: bool| {
        let (world, mut flora, mut fauna) = scene();
        PLAN_OFF.with(|c| c.set(!plans));
        PLANNED.with(|p| p.set(0));
        let mut out = Vec::new();
        for _ in 0..80 {
            fauna.step_with(&world, &mut flora, threads);
            out.push((fauna.save(), cubarium_voxel_flora::snapshot::encode(&flora)));
        }
        PLAN_OFF.with(|c| c.set(false));
        (out, fauna.view().ledger.bites, PLANNED.with(Cell::get))
    };
    for threads in [1, 4] {
        let (serial, bites, none) = run(threads, false);
        let (planned, _, made) = run(threads, true);
        assert_eq!(none, 0, "plans off plans nothing");
        assert!(bites > 0, "the bellwings sip");
        if threads == 1 {
            assert!(made > 0, "sips are planned");
        }
        for (t, (a, b)) in serial.iter().zip(&planned).enumerate() {
            assert!(a.0 == b.0, "{threads} threads, tick {t}: the animals differ with one-read plans");
            assert!(a.1 == b.1, "{threads} threads, tick {t}: the plants differ with one-read plans");
        }
    }
}
