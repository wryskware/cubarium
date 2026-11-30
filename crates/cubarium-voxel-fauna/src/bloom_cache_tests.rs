//! FAUNA-FLOOR: the kept bloom list's law. The expectation every time is a whole read of the
//! plant layer as it stands ([`Blooms::bucketed`]); nothing is pinned. The scenes make the
//! paths the patch must survive really happen, and that is asserted: a spread plant step's
//! splices (stands born, grown and dying in a slice), takes of nectar by bellwings between
//! two reads (listed stands), a reader several plant steps behind, a reload (a new change
//! list) and the blocks re-cut only when the list changed.

use super::super::{BloomBlocks, Blooms};
use super::{BloomCache, PATCH_OFF};
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};

const W: u32 = 24;
const D: u32 = 14;
const H: u32 = 16;
const V: f64 = 0.25;
const S: u32 = 3;

fn plain() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed: 5,
        topology: Topology::Torus,
        day: DayClock { start_hour: 9.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=S {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
            }
        }
    }
    world
}

/// Bloomcrowns quick to flower (across both seams), springturf and glowcaps between them, a
/// plant step every 3 ticks spread over `slices`, and bellwings among the flowers.
fn scene(slices: u32) -> (World, Flora, Fauna) {
    let world = plain();
    let mut config = FloraConfig { step_every: 3, plant_slices: slices, plant_slice_tile: 4, ..FloraConfig::default() };
    config.bloomcrown.nectar_per_s = 0.05;
    config.bloomcrown.nectar_cap = 2e-4;
    let mut flora = Flora::new(config);
    let mut seed = |species: Species, x: i64, z: u32, of_max: f64| {
        let wood = flora.config().species(species).wood_max * of_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species, wood }), "fixture: {species:?} at ({x}, {z})");
    };
    for (x, z, of_max) in [(0, 0, 0.9), (W as i64 - 1, 7, 0.6), (5, 3, 0.8), (12, D - 1, 0.4), (17, 9, 0.95), (9, 11, 0.2), (20, 2, 0.7)] {
        seed(Species::Bloomcrown, x, z, of_max);
    }
    for (x, z) in [(3, 5), (7, 8), (14, 4), (19, 12), (22, 0)] {
        seed(Species::Springturf, x, z, 0.5);
    }
    seed(Species::Glowcap, 10, 6, 0.7);
    let mut fc = FaunaConfig::default();
    for f in Founder::ALL {
        fc.founders[f.index()].active = crate::Activity::Always;
    }
    let mut fauna = Fauna::new(fc);
    for (k, (x, z)) in [(1i64, 1u32), (5, 4), (17, 8), (12, 12), (21, 3), (8, 10)].into_iter().enumerate() {
        let stores = StartingStores { body: 1.0, reserve: 0.2 };
        let founder = Founder::Bellwing;
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder, stores, heading_rad: 1.1 * k as f64 }), "fixture: a bellwing");
    }
    let teachers = fauna.config.teachers;
    let ids: Vec<u64> = fauna.animals().iter().map(|a| a.id).collect();
    for id in ids {
        assert!(fauna.set_controller(id, crate::heuristic(Founder::Bellwing, teachers)));
    }
    (world, flora, fauna)
}

/// What the kept readers saw over a run.
#[derive(Debug, Default)]
struct Seen {
    whole: u32,
    patched: u32,
    /// Patched reads that re-read fewer stands than the layer holds.
    partial: u32,
    /// Patched reads after which the list's entries changed (blocks re-cut).
    recut: u32,
    /// Patched reads that kept the blocks.
    kept_blocks: u32,
    /// Distinct head counts seen.
    heads: Vec<usize>,
}

impl Seen {
    fn book(&mut self, c: &BloomCache, n: usize, heads: usize) {
        let r = c.last;
        if r.whole {
            self.whole += 1;
        } else {
            self.patched += 1;
            self.partial += u32::from(r.stands < n);
            self.recut += u32::from(r.blocks);
            self.kept_blocks += u32::from(!r.blocks);
        }
        if !self.heads.contains(&heads) {
            self.heads.push(heads);
        }
    }
}

fn check(c: &mut BloomCache, world: &World, flora: &Flora, block_m: f64, seen: &mut Seen, what: &str) {
    let view = world.view();
    let fv = flora.view();
    let whole = Blooms::bucketed(&view, &fv, block_m);
    let kept = c.refresh(&view, &fv, block_m);
    assert!(kept.same_as(&whole), "{what}: the kept list is not a whole read's ({} against {} heads)", kept.0.len(), whole.0.len());
    let heads = kept.0.len();
    seen.book(c, fv.stands.len(), heads);
}

/// **The kept list is a whole read's after every tick**, with the plants stepped whole and
/// spread over 6 slices, read every tick and every fourth (several plant steps behind), the
/// plants' and animals' threads at 1, 2 and 8, a reload mid-run, and two block sizes.
#[test]
fn the_kept_blooms_are_a_whole_reads_after_every_tick() {
    let mut every = Seen::default();
    let mut behind = Seen::default();
    for slices in [1u32, 6] {
        for threads in [1usize, 2, 8] {
            let (mut world, mut flora, mut fauna) = scene(slices);
            let (mut each, mut late) = (BloomCache::default(), BloomCache::default());
            for tick in 0..60u32 {
                if tick == 31 {
                    world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&world)).expect("world reloads");
                    flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world)
                        .expect("plants reload");
                    fauna = Fauna::load(&fauna.save()).expect("animals reload");
                }
                world.step();
                flora.step_clocked(&mut world, threads);
                let what = format!("{slices} slices, {threads} threads, tick {tick}");
                check(&mut each, &world, &flora, 1.0, &mut every, &what);
                // The animals take nectar between this read and the next.
                fauna.step_with(&world, &mut flora, threads);
                check(&mut each, &world, &flora, 1.0, &mut every, &format!("{what}, after the animals"));
                if tick % 4 == 3 {
                    check(&mut late, &world, &flora, 2.0, &mut behind, &format!("{what}, read every fourth tick"));
                }
            }
        }
    }
    eprintln!("every tick: {every:?}\nevery fourth: {behind:?}");
    assert!(every.whole > 0 && behind.whole > 0, "no whole read (the first and the reload's are): {every:?}, {behind:?}");
    assert!(every.partial > 0, "no read brought the kept list up from part of the layer: {every:?}");
    assert!(every.recut > 0, "the list never changed between reads: {every:?}");
    assert!(every.heads.len() > 1, "the head count never moved: {every:?}");
    assert!(every.kept_blocks > 0, "no read kept its blocks: {every:?}");
    // A reader several plant steps behind brings its list up through their composed splices.
    assert!(behind.patched > 0, "the late reader never brought its list up: {behind:?}");
}

/// **A read after the block size or the world's plane changed is cut for them**: the same
/// list, the blocks of the new size; a different world reads whole.
#[test]
fn a_new_block_size_or_world_is_read_for_itself() {
    let (mut world, mut flora, _) = scene(6);
    for _ in 0..12 {
        world.step();
        flora.step_clocked(&mut world, 2);
    }
    let mut c = BloomCache::default();
    let mut seen = Seen::default();
    check(&mut c, &world, &flora, 1.0, &mut seen, "first");
    assert!(!c.blooms.as_ref().expect("held").0.is_empty(), "fixture: flowers in nectar");
    check(&mut c, &world, &flora, 3.0, &mut seen, "block 3 m");
    assert!(c.last.whole, "a new block size reads whole");
    let blocks = BloomBlocks::of(&world.view(), &c.blooms.as_ref().expect("held").0, 3.0);
    assert!(c.blooms.as_ref().expect("held").1 == blocks, "the blocks are cut for 3 m");
    let (other, other_flora, _) = scene(1);
    check(&mut c, &other, &other_flora, 3.0, &mut seen, "another layer");
    assert!(c.last.whole, "another plant layer's change list says nothing of this one: read whole");
}

/// What a run leaves after each tick: the animals', the plants' and the world's saves.
fn run(slices: u32, threads: usize, kept: bool) -> Vec<[Vec<u8>; 3]> {
    let (mut world, mut flora, mut fauna) = scene(slices);
    PATCH_OFF.with(|c| c.set(!kept));
    let mut out = Vec::new();
    for _ in 0..45 {
        world.step();
        flora.step_clocked(&mut world, threads);
        fauna.step_with(&world, &mut flora, threads);
        out.push([fauna.save(), cubarium_voxel_flora::snapshot::encode(&flora), cubarium_voxel::snapshot::encode(&world)]);
    }
    PATCH_OFF.with(|c| c.set(false));
    out
}

/// **The animals' tick with the kept list steps to the world a whole read gives**, tick by
/// tick, all three layers, at 1, 2 and 8 threads, plants whole and spread.
#[test]
fn the_tick_with_kept_blooms_steps_to_the_whole_reads_world() {
    for slices in [1u32, 6] {
        for threads in [1usize, 2, 8] {
            let whole = run(slices, threads, false);
            let kept = run(slices, threads, true);
            for (t, (a, b)) in whole.iter().zip(&kept).enumerate() {
                for (k, layer) in ["animals", "plants", "world"].iter().enumerate() {
                    assert!(a[k] == b[k], "{slices} slices, {threads} threads, tick {t}: the {layer} differ with the kept blooms");
                }
            }
        }
    }
}
