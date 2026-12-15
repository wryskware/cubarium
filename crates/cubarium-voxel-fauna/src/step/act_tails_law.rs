//! **ACT-TAILS, independent pass: planned feeding tails step to the serial world.** A child of
//! the implementer's [`super`] test module, sharing its switch ([`super::PLAN_OFF`]) and its
//! turn counter, so it reads nothing of the planned path but the counts.
//!
//! The law (package brief): with planning on, the animals, the plants and the voxel world after
//! every tick are bit-identical to planning off (every feeding search serial), at every thread
//! count. Every expectation here is the plans-off run's state at the same tick, the same thread
//! count and the same between-tick edits; nothing is pinned. Each scene is built so the paths
//! the law has to survive really happen, and that is asserted (taken plans, stale plans, planned
//! litter fragmenting, and the fragmenting's fall back when the ground grew inside the act):
//!
//! - **contested stocks** (plants not stepped): last bites of litter at the world's wrap seam
//!   shared by shredders and a capgnawer, a bloomcrown standing in litter shared by a grazer and
//!   shredders, a vine bloom with almost no nectar shared by perched bellwings, glowcaps shared
//!   by capgnawers;
//! - **a living world** (water, plants and animals stepped as the app does): plant steps every
//!   few ticks, whole (`plant_slices` 1) and spread (20), so some acts follow a plant step and
//!   some do not; sloppy loftstriders spilling litter onto bare faces and seedporters voiding
//!   seeds (both add ground entries inside the act), seedporters brushing the vine the
//!   bellwings sip, carrion beside the shredders and a lanternjaw, the Veilhound; a litter face
//!   excavated between two ticks; and a save and load mid-run (the load cuts the vine's blooms,
//!   LOAD-EQUAL, so sips are planned straight after it as in a layer never saved).

use std::cell::Cell;

use super::{PLAN_OFF, TURNS};
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Site, Species, SpurPhase, VineSeed,
};

thread_local! {
    /// A shredder's planned litter fragmenting at its take: (marked from the plan, found
    /// again serially because the ground's length changed since the plan).
    static FRAGMENTS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// Test-only plumbing in [`super::super::bite_take`]: a planned fragmenting was used
/// (`true`) or fell back to the serial one (`false`).
pub(in crate::step::act) fn fragment(planned: bool) {
    FRAGMENTS.with(|t| {
        let (a, b) = t.get();
        t.set(if planned { (a + 1, b) } else { (a, b + 1) });
    });
}

const W: u32 = 24;
const D: u32 = 12;
const H: u32 = 16;
const V: f64 = 0.25;
const S: u32 = 3;
const WALL_X: u32 = 19;

/// A soil plain `S` deep with a rock wall at `WALL_X`, z 0..D, six cells high.
fn plain(water: bool) -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed: 11,
        day: DayClock { start_hour: 10.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=S {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in S + 1..=S + 6 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    if water {
        let c = world.config().clone();
        let m = cubarium_voxel::Materials::DEFAULT;
        let fc = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * c.voxel_volume();
        for z in 0..D {
            for x in 0..i64::from(W) {
                for y in 1..=S {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
                }
            }
        }
    }
    world
}

/// The vine on the wall's west face, rows `S+1..=S+4`, z `z0..z1`, every face in flower
/// holding `nectar`.
fn vine(world: &World, flora: &mut Flora, z0: u32, z1: u32, nectar: f64) {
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
    for f in faces {
        assert!(flora.set_spur(f, SpurPhase::Flower, nectar), "fixture: a flower");
    }
}

fn seed(world: &World, flora: &mut Flora, species: Species, x: i64, z: u32, of_max: f64) {
    if species == Species::Glowcap {
        let caps = flora.config().mycelium.troop_min_kg * of_max;
        flora.seed_troop(world, Site { x: x as u32, y: S, z }, caps, caps).unwrap();
        return;
    }
    let wood = flora.config().species(species).wood_max * of_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z, species, wood }), "fixture: {species:?} at ({x}, {z})");
}

fn pool(flora: &mut Flora, kind: DepositKind, x: u32, z: u32, organic: f64) {
    let energy = if kind == DepositKind::Carrion { 7.0 * organic } else { 2.0 * organic };
    assert!(flora.deposit(Site { x, y: S, z }, Deposit { kind, organic, mineral: 0.02 * organic, energy }), "fixture: {kind:?}");
}

/// Every founder active, hungry bodies (flyers full, as the implementer's scene has them).
fn fauna_for(world: &World, bodies: &[(Founder, i64, u32)]) -> Fauna {
    let mut config = FaunaConfig::default();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    let mut fauna = Fauna::new(config);
    for (k, &(founder, x, z)) in bodies.iter().enumerate() {
        let stores = if founder == Founder::Bellwing {
            StartingStores { body: 1.0, reserve: 1.0 }
        } else {
            StartingStores { body: 0.8, reserve: 0.2 }
        };
        let heading_rad = 0.9 * k as f64;
        assert!(
            fauna.apply(world, Command::IntroduceFounder { x, z, founder, stores, heading_rad }),
            "fixture: introduce {} at ({x}, {z})",
            founder.name()
        );
    }
    let teachers = fauna.config.teachers;
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    for (id, f) in ids {
        assert!(fauna.set_controller(id, crate::heuristic(f, teachers)));
        if f == Founder::Bellwing {
            // Perched against the wall, the mouth within reach of its flowers.
            let mut a = fauna.body_mut(id);
            a.site.x = WALL_X - 1;
            a.pose.x = (f64::from(WALL_X) - 0.5) * V;
            let site = a.site;
            crate::flight::perch_on_face(&mut a, site);
        } else {
            fauna.body_mut(id).eating = true;
        }
    }
    fauna
}

/// **Contested stocks**, the plants not stepped (so every change inside an act is a take).
fn contested() -> (World, Flora, Fauna) {
    let world = plain(false);
    let mut flora = Flora::new(FloraConfig::default());
    // Flowers with almost no nectar: the first sip of a tick drains the bloom it reaches.
    vine(&world, &mut flora, 0, 4, 2e-6);
    // Glowcaps for two capgnawers; a bloomcrown standing in litter for a grazer and shredders.
    seed(&world, &mut flora, Species::Glowcap, 10, 9, 0.7);
    seed(&world, &mut flora, Species::Glowcap, 11, 10, 0.7);
    seed(&world, &mut flora, Species::Bloomcrown, 8, 3, 0.7);
    pool(&mut flora, DepositKind::Litter, 8, 3, 0.2);
    pool(&mut flora, DepositKind::Litter, 9, 3, 0.2);
    // Litter across the world's wrap seam (x = W−1 | 0): a few faces of one last bite each, a
    // few rich ones beside them, so a shredder's reach and its fragmenting cross the seam.
    for (x, z, organic) in [(W - 1, 5, 2e-5), (0, 5, 2e-5), (0, 6, 0.3), (W - 1, 6, 0.3), (1, 5, 2e-5), (1, 6, 0.3), (W - 2, 5, 0.3)] {
        pool(&mut flora, DepositKind::Litter, x, z, organic);
    }
    let mut bodies = Vec::new();
    for k in 0..5u32 {
        bodies.push((Founder::Blind, [0, i64::from(W) - 1, 1, 0, i64::from(W) - 2][k as usize], 5 + k % 2));
    }
    bodies.push((Founder::Capgnawer, 0, 5)); // a capgnawer's litter bite on the shredders' faces
    bodies.push((Founder::Capgnawer, 10, 9));
    bodies.push((Founder::Capgnawer, 11, 10));
    bodies.push((Founder::Browser, 8, 3)); // the grazer and two shredders on one face
    bodies.push((Founder::Blind, 8, 3));
    bodies.push((Founder::Blind, 9, 3));
    for z in [1u32, 1, 2, 2, 1] {
        bodies.push((Founder::Bellwing, i64::from(WALL_X) - 4, z));
    }
    let fauna = fauna_for(&world, &bodies);
    (world, flora, fauna)
}

/// **A living world**: water, plants on their clock (a plant step every 4 ticks, spread over
/// `slices`), and every kind of eater beside the planned ones.
fn living(slices: u32) -> (World, Flora, Fauna) {
    let world = plain(true);
    let mut config = FloraConfig { step_every: 4, plant_slices: slices, plant_slice_tile: 4, ..FloraConfig::default() };
    config.lanternberry.fruit_per_s = 1e-3;
    config.lanternberry.fruit_cap = 2e-3;
    let mut flora = Flora::new(config);
    vine(&world, &mut flora, 0, 8, 2e-4);
    for (sp, x, z) in [
        (Species::Bloomcrown, 4, 2),
        (Species::Bloomcrown, 5, 3),
        (Species::Bloomcrown, 13, 8),
        (Species::Lanternberry, 14, 2),
        (Species::Glowcap, 9, 9),
        (Species::Glowcap, 10, 10),
    ] {
        seed(&world, &mut flora, sp, x, z, 0.9);
    }
    for x in 0..3u32 {
        for z in 6..9u32 {
            pool(&mut flora, DepositKind::Litter, (x + W - 1) % W, z, 0.25);
        }
    }
    pool(&mut flora, DepositKind::Carrion, 1, 9, 0.4);
    pool(&mut flora, DepositKind::Carrion, 2, 6, 0.4);
    // The spillers and the seed voiders first: lower ids, so their turns come before the
    // shredders' and the ground they grow inside the act is grown before a shredder's take.
    let mut bodies = vec![
        (Founder::Loftstrider, 4, 3),
        (Founder::Loftstrider, 13, 7),
        (Founder::Seedporter, 16, 3),
        (Founder::Seedporter, 2, 7),
    ];
    for k in 0..6u32 {
        bodies.push((Founder::Blind, i64::from((k % 3 + W - 1) % W), 6 + k % 3));
    }
    bodies.extend([
        (Founder::Browser, 4, 2),
        (Founder::Browser, 5, 4),
        (Founder::Capgnawer, 9, 9),
        (Founder::Capgnawer, 1, 8),
        (Founder::Lanternjaw, 2, 9),
        (Founder::Chorister, 20, 10),
    ]);
    for z in [1u32, 2, 3, 3, 5, 6] {
        bodies.push((Founder::Bellwing, i64::from(WALL_X) - 4, z));
    }
    let fauna = fauna_for(&world, &bodies);
    (world, flora, fauna)
}

/// What a run leaves after each tick: the animals' save, the plants' save, the world's save.
type Ticks = Vec<[Vec<u8>; 3]>;

#[derive(Clone, Copy, Debug, Default)]
struct Turns {
    taken: u64,
    stale: u64,
    fragment_planned: u64,
    fragment_fallback: u64,
}

impl std::ops::AddAssign for Turns {
    fn add_assign(&mut self, o: Turns) {
        self.taken += o.taken;
        self.stale += o.stale;
        self.fragment_planned += o.fragment_planned;
        self.fragment_fallback += o.fragment_fallback;
    }
}

/// How a run steps besides the animals.
#[derive(Clone, Copy)]
struct Loop {
    ticks: u32,
    /// Step the water and the plants before the animals, as the app does.
    plants: bool,
    /// Excavate this litter face between two ticks (before this tick).
    excavate: Option<(u32, Site)>,
    /// Save and load all three layers before this tick.
    reload: Option<u32>,
}

fn run(make: &dyn Fn() -> (World, Flora, Fauna), l: Loop, threads: usize, plans: bool) -> (Ticks, Turns) {
    let (mut world, mut flora, mut fauna) = make();
    PLAN_OFF.with(|c| c.set(!plans));
    TURNS.with(|t| t.set((0, 0)));
    FRAGMENTS.with(|t| t.set((0, 0)));
    let mut out = Vec::new();
    for tick in 0..l.ticks {
        if let Some((at, site)) = l.excavate
            && at == tick
        {
            assert!(flora.view().ground_at(site).is_some(), "fixture: the excavated face has ground");
            flora.excavate(site);
            assert!(flora.view().ground_at(site).is_none(), "fixture: the face's ground entry is gone");
        }
        if l.reload == Some(tick) {
            world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&world)).expect("world reloads");
            flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world)
                .expect("plants reload");
            fauna = Fauna::load(&fauna.save()).expect("animals reload");
        }
        if l.plants {
            world.step();
            flora.step_clocked(&mut world, threads);
        }
        fauna.step_with(&world, &mut flora, threads);
        out.push([fauna.save(), cubarium_voxel_flora::snapshot::encode(&flora), cubarium_voxel::snapshot::encode(&world)]);
    }
    PLAN_OFF.with(|c| c.set(false));
    let (taken, stale) = TURNS.with(|t| t.get());
    let (fragment_planned, fragment_fallback) = FRAGMENTS.with(|t| t.get());
    (out, Turns { taken, stale, fragment_planned, fragment_fallback })
}

/// The law for one scene and loop at each thread count: plans on against plans off, tick by
/// tick, all three layers. The plans-off run must make no plan. The turns of the planned runs.
fn law(what: &str, make: &dyn Fn() -> (World, Flora, Fauna), l: Loop, threads: &[usize]) -> Turns {
    let mut sum = Turns::default();
    for &n in threads {
        let (serial, off) = run(make, l, n, false);
        assert_eq!((off.taken, off.stale, off.fragment_planned, off.fragment_fallback), (0, 0, 0, 0), "{what}, {n} threads: plans off made a plan");
        let (planned, on) = run(make, l, n, true);
        for (t, (a, b)) in serial.iter().zip(&planned).enumerate() {
            for (k, layer) in ["animals", "plants", "world"].iter().enumerate() {
                assert!(a[k] == b[k], "{what}, {n} threads, tick {t}: the {layer} differ with plans ({on:?})");
            }
        }
        eprintln!("{what}, {n} threads: {on:?}");
        sum += on;
    }
    sum
}

/// **Shared stocks: later eaters' plans go stale through earlier eaters' takes, and the world
/// is the serial one's** at 1, 2 and 8 threads. Last bites of litter at the wrap seam
/// (shredders and a capgnawer), a stand in litter (a grazer and shredders), a nearly dry vine
/// bloom (bellwings), glowcaps (capgnawers).
#[test]
fn contested_stocks_step_to_the_serial_world() {
    let l = Loop { ticks: 40, plants: false, excavate: None, reload: None };
    let turns = law("contested", &contested, l, &[1, 2, 8]);
    assert!(turns.taken > 0, "no plan was taken: {turns:?}");
    assert!(turns.stale > 0, "no plan went stale: {turns:?}");
    assert!(turns.fragment_planned > 0, "no planned litter fragmenting was used: {turns:?}");
    // The fixture's stocks really were eaten: the litter on the seam's faces went down.
    let (world, mut flora, mut fauna) = contested();
    let seam = |flora: &Flora| -> f64 {
        [(W - 1, 5), (0, 5), (1, 5), (W - 1, 6), (0, 6), (1, 6)]
            .iter()
            .map(|&(x, z)| flora.view().ground_at(Site { x, y: S, z }).map_or(0.0, |g| g.litter))
            .sum()
    };
    let before = seam(&flora);
    for _ in 0..l.ticks {
        fauna.step_with(&world, &mut flora, 2);
    }
    assert!(seam(&flora) < before, "no litter at the seam was eaten");
}

/// **A living world on its plant clock, whole and spread, steps to the serial world**: plant
/// steps every 4 ticks (`plant_slices` 1 and 20), ground grown inside acts by spills and
/// voided seeds (the planned fragmenting must fall back), a litter face excavated between two
/// ticks, carrion and hunters beside the planned eaters, seedporters brushing the sipped vine.
#[test]
fn a_living_world_on_its_plant_clock_steps_to_the_serial_world() {
    let mut turns = Turns::default();
    let l = Loop { ticks: 48, plants: true, excavate: Some((20, Site { x: 1, y: S, z: 7 })), reload: None };
    for slices in [1u32, 20] {
        turns += law(&format!("living, {slices} slices"), &move || living(slices), l, &[2, 8]);
    }
    assert!(turns.taken > 0, "no plan was taken: {turns:?}");
    assert!(turns.stale > 0, "no plan went stale: {turns:?}");
    assert!(turns.fragment_fallback > 0, "no planned fragmenting fell back (the ground never grew inside an act): {turns:?}");
    // The plant clock really ran, and the spread one differently: the two settings' plants part.
    let (whole, _) = run(&|| living(1), l, 2, false);
    let (spread, _) = run(&|| living(20), l, 2, false);
    assert!(whole.iter().zip(&spread).any(|(a, b)| a[1] != b[1]), "plant_slices 1 and 20 stepped the same plants");
}

/// **A save and load mid-run steps to the serial world**, at 1 thread and 8: the plans-off and
/// plans-on runs both reload at the same tick. Since LOAD-EQUAL the load cuts the vine's blooms
/// (`Cover::indexed_for` true), as a layer never saved has them, so sips are planned after it.
#[test]
fn a_save_and_load_mid_run_steps_to_the_serial_world() {
    let (world, flora, _) = living(20);
    let loaded = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world).expect("reload");
    let fv = loaded.view();
    assert!(fv.cover.face_count() > 0, "fixture: the vine is there");
    assert!(fv.cover.indexed_for(fv.config), "fixture: a loaded vine's blooms are cut at the load");
    let l = Loop { ticks: 30, plants: true, excavate: None, reload: Some(13) };
    let turns = law("reloaded", &|| living(20), l, &[1, 8]);
    assert!(turns.taken > 0 && turns.stale > 0, "the reloaded runs took and refused plans: {turns:?}");
}

/// **A shredder's fragmenting reach at the wrap seam names the faces within the radius, worked
/// by hand**, and marking it marks those faces and no other. Radius 0.3 m at 0.25 m voxels
/// (1.2 cells): from (0, S, 5) the faces at (W−1|0|1, S, 5) and (0, S, 4|6) are within
/// (distance 1 ≤ 1.2), the diagonal (W−1, S, 4) is not (√2 > 1.2), nor (2, S, 5) or
/// (W−2, S, 5) (2 > 1.2), nor a face a row up at the same column (which is not ground here).
#[test]
fn the_fragment_reach_at_the_wrap_seam_is_the_hand_worked_one() {
    let world = plain(false);
    let mut flora = Flora::new(FloraConfig { litter_fragment_radius_m: 0.3, ..FloraConfig::default() });
    let within = [(W - 1, 5), (0, 5), (1, 5), (0, 4), (0, 6)];
    let beyond = [(W - 1, 4), (2, 5), (W - 2, 5), (1, 6), (W - 1, 6)];
    for &(x, z) in within.iter().chain(&beyond) {
        pool(&mut flora, DepositKind::Litter, x, z, 0.1);
    }
    let view = world.view();
    let reach = flora.litter_fragment_reach(&view, Site { x: 0, y: S, z: 5 }).expect("a narrow radius has a reach");
    let named: Vec<(u32, u32)> = {
        let g = flora.view().ground;
        reach.iter().map(|&k| (g[k as usize].site.x, g[k as usize].site.z)).collect()
    };
    let mut want: Vec<(u32, u32)> = within.to_vec();
    want.sort_unstable_by_key(|&(x, z)| (x, z));
    let mut got = named.clone();
    got.sort_unstable_by_key(|&(x, z)| (x, z));
    assert_eq!(got, want, "the reach names the faces within 1.2 cells across the seam");
    assert!(reach.windows(2).all(|w| w[0] < w[1]), "the reach is ascending, each face once: {reach:?}");
    flora.fragment_litter_at(&reach);
    for g in flora.view().ground {
        let inside = within.contains(&(g.site.x, g.site.z));
        assert_eq!(g.fragmented_s > 0.0, inside, "face ({}, {}) fragmented: {}", g.site.x, g.site.z, g.fragmented_s);
    }
}
