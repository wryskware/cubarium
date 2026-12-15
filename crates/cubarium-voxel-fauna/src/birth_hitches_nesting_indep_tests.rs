//! **BIRTH-HITCHES, independent pass: nesting's flower reads and disc radii on the pool**
//! (mounted in `nesting`).
//!
//! The oracles are `units` and `free_discs` as they stood at 9495f21ec, copied below as
//! `base_units` and `base_free_discs`: one scan of the stands then the ordered set of blooms,
//! and the greedy pass reading each radius as it goes. The pooled reads must equal them at any
//! thread count and run size: units inside held discs, units tying in position, more runs than
//! units, and none. Then the real nesting step on a wall of 144 flowering faces (enough units
//! that the radii split into several pool jobs at 8 threads) gives the same animal layer at 1
//! and 8 threads after each step. Fixture values are labelled; no tuned number is asserted.

use super::*;
use crate::{Command, Fauna, FaunaConfig, Pose, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, FloraConfig, Species, VineSeed};

const BW: Founder = Founder::Bellwing;

// ------------------------------------------------------------------ the base reads (9495f21ec)

fn base_units(view: &VoxelView<'_>, fv: &FloraView<'_>, cell_m: f64) -> Units {
    let v = view.config.voxel_m;
    let mut list = Vec::new();
    for s in fv.stands.iter() {
        let sc = fv.config.species(s.species);
        if !(sc.nectar_per_s > 0.0) {
            continue;
        }
        if s.crop.phase == CropPhase::Flower || s.nectar > 0.0 {
            list.push(Unit { x_m: (f64::from(s.site.x) + 0.5) * v, z_m: (f64::from(s.site.z) + 0.5) * v, stand: Some(s.site) });
        }
    }
    if fv.cover.face_count() > 0 {
        let blooms: std::collections::BTreeSet<cubarium_voxel_flora::Face> =
            fv.cover.flower_phase_in_slots().filter(|(_, c)| c.spur == SpurPhase::Flower).map(|(_, c)| fv.cover.bloom_of(c.face)).collect();
        for b in blooms {
            list.push(Unit { x_m: (f64::from(b.x) + 0.5) * v, z_m: (f64::from(b.z) + 0.5) * v, stand: None });
        }
    }
    Units::of(view, list, cell_m)
}

fn base_free_discs(u: &Units, t: &Nesting, held: &[Disc], ring: WrapM) -> Vec<Disc> {
    let k = t.patch_units.ceil().max(1.0) as usize;
    let mut discs: Vec<Disc> = held.to_vec();
    let mut scratch = Vec::new();
    let mut free = Vec::new();
    for unit in &u.list {
        if discs.iter().any(|d| ring.dist2((unit.x_m, unit.z_m), (d.x_m, d.z_m)) <= d.r_m * d.r_m) {
            continue;
        }
        let Some(r) = u.kth_within(unit.x_m, unit.z_m, k, t.patch_radius_m, &mut scratch) else { continue };
        let d = Disc { owner: u64::MAX, male: None, x_m: unit.x_m, z_m: unit.z_m, r_m: r };
        if fits(&discs, &d, ring) {
            discs.push(d);
            free.push(d);
        }
    }
    free
}

/// Discs to the bit.
fn disc_bits(d: &[Disc]) -> Vec<(u64, Option<u64>, [u64; 3])> {
    d.iter().map(|d| (d.owner, d.male, [d.x_m.to_bits(), d.z_m.to_bits(), d.r_m.to_bits()])).collect()
}

fn unit_bits(u: &[Unit]) -> Vec<(u64, u64, Option<Site>)> {
    u.iter().map(|u| (u.x_m.to_bits(), u.z_m.to_bits(), u.stand)).collect()
}

/// The bellwing's nesting table with an explicit claim: `units` units within `radius_m`.
fn table(units: f64, radius_m: f64) -> Nesting {
    let mut t = FaunaConfig::default().founders[BW.index()].nest.expect("the bellwing nests");
    t.patch_units = units;
    t.patch_radius_m = radius_m;
    t
}

// ------------------------------------------------------------------ the reads alone

/// fixture: 24 × 12 × 16 at 0.25 m, soil rows 1–3, a rock wall at x 18 (z 2–13, rows 1–9).
fn small_world() -> World {
    let mut w = World::empty(VoxelConfig { width: 24, height: 12, depth: 16, voxel_m: 0.25, seed: 5, day: DayClock { mode: DayMode::Off, ..DayClock::default() }, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    for z in 0..16 {
        for x in 0..24 {
            for y in 1..=3 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    for z in 2..=13 {
        for y in 1..=9 {
            w.apply(WorldCommand::SetMaterial { x: 18, y, z, material: Material::Rock });
        }
    }
    w
}

/// **The flowering units read on the pool are the base scan's**, unit for unit and in order:
/// nine crowns in nectar (seeded out of site order) and a vine with flowering and bare faces in
/// two blooms' worth of rows, at 1, 2, 3 and 8 threads and runs of 1, 2, 5 and the shipped
/// size; and none at all on bare plants.
#[test]
fn the_units_read_on_the_pool_are_the_base_scans() {
    let mut world = small_world();
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    let wood = 0.23 * flora.config().species(Species::Bloomcrown).wood_max;
    for (x, z) in [(14, 12), (2, 3), (8, 9), (4, 13), (12, 1), (6, 6), (10, 4), (2, 10), (14, 7)] {
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Bloomcrown, wood }), "fixture: crown at ({x}, {z})");
    }
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let first = Face::new(18, 4, 2, FaceDir::NegX);
    let vine = flora.seed_vine(&world, VineSeed { root: Site { x: 17, y: 3, z: 2 }, first, reserve: 100.0, lineage: None }).expect("fixture: a vine");
    let mut k = 0;
    for z in 2..=13 {
        for y in 4..=8 {
            let f = Face::new(18, y, z, FaceDir::NegX);
            if f != first {
                assert!(flora.cover_face(&world, vine, f, 1.0), "fixture: cover {f:?}");
            }
            if (y + z) % 3 != 0 {
                assert!(flora.set_spur(f, SpurPhase::Flower, 1e-4), "fixture: a flower on {f:?}");
                k += 1;
            }
        }
    }
    let view = world.view();
    let fv = flora.view();
    let base = base_units(&view, &fv, 0.5);
    let stands = base.list.iter().filter(|u| u.stand.is_some()).count();
    assert!(stands >= 6, "fixture: crowns in nectar ({stands})");
    assert!(base.list.len() > stands + 1, "fixture: blooms as units ({} of {k} flowering faces)", base.list.len() - stands);
    for threads in [1, 2, 3, 8] {
        for per in [1, 2, 5, UNIT_READS_PER_JOB] {
            let got = units_split(&view, &fv, 0.5, threads, per);
            assert_eq!(unit_bits(&got.list), unit_bits(&base.list), "{threads} threads, runs of {per}");
        }
        assert_eq!(unit_bits(&units_on(&view, &fv, 0.5, threads).list), unit_bits(&base.list), "{threads} threads, shipped runs");
    }
    // None: bare plants.
    let bare = Flora::new(FloraConfig::default());
    let fv = bare.view();
    for threads in [1, 8] {
        assert!(units_split(&view, &fv, 0.5, threads, 1).list.is_empty(), "no flowers, no units ({threads} threads)");
    }
}

/// A small xorshift stream for scattered units (no tuned number depends on it).
struct Stream(u64);

impl Stream {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// **The free patches with radii read on the pool are the base greedy pass's**, disc for disc
/// to the bit: on a 21 m torus, units scattered by a fixed stream with some stacked on one point
/// (ties in order), some exactly on a held disc's rim and some inside held discs; at 2, 3 and 8
/// threads and runs of 1, 3 and 7 units and the shipped size; with more runs than units (five
/// units, runs of one on eight threads); with no units; and with every unit held.
#[test]
fn the_free_patches_read_on_the_pool_are_the_base_passs() {
    let torus = World::empty(VoxelConfig { width: 21, height: 8, depth: 21, voxel_m: 1.0, topology: Topology::Torus, seed: 3, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    let view = torus.view();
    let ring = torus.config().wrap_m();
    let t = table(5.0, 3.0);
    let held = [Disc { owner: 1, male: None, x_m: 4.0, z_m: 4.0, r_m: 2.0 }, Disc { owner: 2, male: Some(3), x_m: 15.0, z_m: 19.5, r_m: 2.5 }];
    let mut s = Stream(0x9e37_79b9_7f4a_7c15);
    let mut list: Vec<Unit> = (0..220).map(|_| Unit { x_m: 21.0 * s.unit(), z_m: 21.0 * s.unit(), stand: None }).collect();
    // Stacked units (ties), on the first held disc's rim, inside both held discs, and over the
    // x and z seams.
    for _ in 0..4 {
        list.insert(30, Unit { x_m: 10.0, z_m: 10.0, stand: None });
    }
    list.insert(5, Unit { x_m: 6.0, z_m: 4.0, stand: None });
    list.insert(7, Unit { x_m: 4.5, z_m: 4.5, stand: None });
    list.insert(9, Unit { x_m: 15.0, z_m: 0.5, stand: None });
    list.push(Unit { x_m: 20.9, z_m: 20.9, stand: None });
    list.push(Unit { x_m: 0.1, z_m: 0.2, stand: None });
    let u = Units::of(&view, list.clone(), t.patch_radius_m);
    let base = base_free_discs(&u, &t, &held, ring);
    assert!(base.len() > 5, "fixture: the pass finds free patches ({})", base.len());
    assert_eq!(list.iter().filter(|x| x.x_m == 10.0 && x.z_m == 10.0).count(), 4, "fixture: four units stacked on one point");
    assert!(list.iter().any(|x| ring.dist2((x.x_m, x.z_m), (held[0].x_m, held[0].z_m)) == held[0].r_m * held[0].r_m), "fixture: a unit exactly on a held rim");
    for threads in [2, 3, 8] {
        for per in [1, 3, 7, UNITS_PER_JOB] {
            let got = free_discs_split(&u, &t, &held, ring, threads, per);
            assert_eq!(disc_bits(&got), disc_bits(&base), "{threads} threads, runs of {per}");
        }
        assert_eq!(disc_bits(&free_discs_on(&u, &t, &held, ring, threads)), disc_bits(&base), "{threads} threads, shipped runs");
    }
    // More runs than units.
    let few = Units::of(&view, list[..5].to_vec(), t.patch_radius_m);
    let t2 = table(2.0, 6.0);
    let base_few = base_free_discs(&few, &t2, &[], ring);
    assert!(!base_few.is_empty(), "fixture: five units hold a patch");
    assert_eq!(disc_bits(&free_discs_split(&few, &t2, &[], ring, 8, 1)), disc_bits(&base_few), "five units in runs of one, eight threads");
    // No units.
    let none = Units::of(&view, Vec::new(), t.patch_radius_m);
    assert!(free_discs_split(&none, &t, &held, ring, 8, 1).is_empty(), "no units, no patches");
    // Every unit inside a held disc.
    let all = [Disc { owner: 9, male: None, x_m: 10.5, z_m: 10.5, r_m: 30.0 }];
    assert!(free_discs_split(&u, &t, &all, ring, 8, 1).is_empty(), "every unit held, no free patch");
}

// ------------------------------------------------------------------ the real step

/// fixture: 32 × 16 × 48 at 0.25 m, soil rows 1–2, a rock wall at x 24 along every z (rows
/// 1–8), the day off.
fn wall_world() -> World {
    let mut w = World::empty(VoxelConfig { width: 32, height: 16, depth: 48, voxel_m: 0.25, seed: 9, day: DayClock { mode: DayMode::Off, ..DayClock::default() }, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    for z in 0..48 {
        for x in 0..32 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=8 {
            w.apply(WorldCommand::SetMaterial { x: 24, y, z, material: Material::Rock });
        }
    }
    w
}

/// A bellwing of the asked sex aloft at `(x, z)`; bodies of the other sex made on the way are
/// parked at the world's far corner, away from the wall.
fn bellwing(fauna: &mut Fauna, world: &World, x: f64, z: f64, female: bool) -> u64 {
    loop {
        let id = fauna.view().ledger.births;
        let ok = is_female(id) == female;
        let pose = if ok { Pose { x, z, heading_rad: 0.0, y_m: 1.5 } } else { Pose { x: 0.5, z: 0.5, heading_rad: 0.0, y_m: 1.5 } };
        assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::FULL }), "fixture: a bellwing aloft at {pose:?} (band max {:?})", fauna.config().founder(BW).flight.map(|f| f.band_max_m));
        if ok {
            return id;
        }
    }
}

/// The wall world: three rows of flowering faces along the wall (144 units, blooms off so each
/// face is its own), a female on the wall's flowers (she claims), two females off the flowers
/// (they seek free patches round her claim), and a male.
fn nest_scene() -> (World, Flora, Fauna) {
    let world = wall_world();
    let mut fc = FloraConfig::default();
    fc.latticevine.faces_per_bloom = 0.0;
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    let first = Face::new(24, 3, 0, FaceDir::NegX);
    let vine = flora.seed_vine(&world, VineSeed { root: Site { x: 23, y: 2, z: 0 }, first, reserve: 100.0, lineage: None }).expect("fixture: the wall vine");
    for z in 0..48 {
        for y in 3..=5 {
            let f = Face::new(24, y, z, FaceDir::NegX);
            if f != first {
                assert!(flora.cover_face(&world, vine, f, 1.0), "fixture: cover {f:?}");
            }
            assert!(flora.set_spur(f, SpurPhase::Flower, 1e-4), "fixture: a flower on {f:?}");
        }
    }
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[BW.index()];
    p.active = crate::Activity::Always;
    let mut t = p.nest.expect("the bellwing nests");
    t.step_s = DT;
    t.patch_units = 7.0;
    t.patch_radius_m = 1.5;
    t.keep_units = 0.0;
    t.seek_m = 30.0;
    p.nest = Some(t);
    let mut fauna = Fauna::new(c);
    bellwing(&mut fauna, &world, 5.0, 4.0, true);
    bellwing(&mut fauna, &world, 2.0, 8.0, true);
    bellwing(&mut fauna, &world, 2.0, 2.0, true);
    bellwing(&mut fauna, &world, 5.0, 6.0, false);
    (world, flora, fauna)
}

fn nest_step(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    let view = world.view();
    fauna.lane(|cx| {
        let mut born = Vec::new();
        step(cx, &view, flora, &mut born);
        assert!(born.is_empty(), "fixture: no fledglings in three steps");
    });
    fauna.tick += 1;
}

/// **The nesting step on the pool is the step on one thread**: the saved animal layer after each
/// of three nesting steps, at 8 threads, is the one-thread layer's, on a wall with enough units
/// that the radii run in several pool jobs; one female holds a claim and the others seek.
#[test]
fn the_nesting_step_on_the_pool_is_the_step_on_one_thread() {
    let (world, flora, fauna) = nest_scene();
    let t = fauna.config().founders[BW.index()].nest.expect("nest");
    let n = base_units(&world.view(), &flora.view(), t.patch_radius_m).list.len();
    assert!(crate::par::ranges(n, 8 * RADII_JOBS_PER_THREAD, UNITS_PER_JOB).len() > 1, "fixture: {n} units run in several jobs at 8 threads");
    let run = |threads: usize| -> (Vec<Vec<u8>>, Fauna) {
        let (world, mut flora, mut fauna) = nest_scene();
        fauna.set_pool_threads(threads);
        let mut out = Vec::new();
        for _ in 0..3 {
            nest_step(&mut fauna, &world, &mut flora);
            out.push(fauna.save());
        }
        (out, fauna)
    };
    let (one, fauna1) = run(1);
    let females: Vec<&Animal> = fauna1.animals().iter().filter(|a| a.founder == Some(BW) && is_female(a.id)).collect();
    assert!(females.iter().any(|a| a.nesting.patch.is_some()), "fixture: a female holds a claim");
    assert!(females.iter().any(|a| a.nesting.patch.is_none() && a.nesting.seek.is_some()), "fixture: a patchless female seeks a free patch");
    let (eight, _) = run(8);
    for (k, (a, b)) in eight.iter().zip(&one).enumerate() {
        assert!(a == b, "8 threads, nesting step {k}: the animal layer differs");
    }
}
