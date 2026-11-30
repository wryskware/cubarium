//! **PLANT-SPREAD G: a slice's step costs its own slice and what changed** (the 2026-11-29
//! audit, P2). A spread step used to find its slice's stands by a pass over the whole list and
//! build the seed bank's column index from the whole list, both once a slice (20 times a
//! clock). Now the index is carried from slice to slice and repaired where the stand list
//! changed, and the slice's stands are read off it. Checked by counts
//! ([`cubarium_voxel_flora::take_spread_work`]) on a crowded plain, and by the plants: a run
//! through the index ends with the stands a run without one ends with. No tuned number is
//! pinned; the counts are printed for the record (`--nocapture`).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};
use cubarium_voxel_flora::{ColumnIndex, Command, Flora, FloraConfig, Species, SpreadWork, take_spread_work};

const E: u32 = 40;

/// A wet soil plain `width × depth` at 0.125 m, two voxels deep, no rain.
fn plain(width: u32, depth: u32) -> World {
    let config = VoxelConfig { width, height: 10, depth, voxel_m: 0.125, seed: 5, rain_m_per_s: 0.0, ..VoxelConfig::default() };
    let mut world = World::empty(config.clone());
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.8 * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Every other column or so seeded with a keyed mix of species and sizes, spread over 20
/// slices of 16-column tiles (the shipped spread) under the column index `mode`.
fn seeded(world: &World, mode: ColumnIndex) -> Flora {
    let config = FloraConfig { step_every: E, plant_slices: 20, plant_slice_tile: 16, column_index: mode, ..FloraConfig::for_voxel_size(0.125) };
    let mut flora = Flora::new(config);
    let c = world.config().clone();
    let mut h: u64 = 0x9e37_79b9_7f4a_7c15;
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            h = h.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let r = h >> 33;
            if r % 5 >= 3 {
                continue;
            }
            let species = Species::ALL[(r / 5) as usize % Species::ALL.len()];
            let sc = flora.config().species(species).clone();
            let wood = sc.alive_min + ((r >> 8) % 1000) as f64 / 1000.0 * (sc.wood_max - sc.alive_min);
            flora.apply(world, Command::Seed { x, z, species, wood });
        }
    }
    flora
}

/// **After its first, no slice's step reads the whole stand list to find its own stands or
/// to build the column index**; each tick's column work is the slabs its edits touched, less
/// than a whole build's; and the plants end as a run without the index ends.
#[test]
fn a_slice_step_finds_its_stands_and_keeps_its_column_index_without_a_whole_pass() {
    let (w, d) = (128u32, 64u32);
    let mut world = plain(w, d);
    let mut flora = seeded(&world, ColumnIndex::Index);
    let mut plain_run = seeded(&world, ColumnIndex::Off);
    let mut world_off = world.clone();
    let mut removed_by_steps = 0usize;
    let n0 = flora.view().stands.len();
    assert!(n0 > 2000, "a crowded plain: {n0} stands");
    let mut first = true;
    let (mut ticks, mut sum) = (0u64, SpreadWork::default());
    let mut worst_repair = 0u64;
    let mut h: u64 = 17;
    for t in 0..3 * u64::from(E) {
        let before = flora.view().stands.len();
        // From the second clock, a few patches flooded a metre deep each tick: their stands
        // drown on their slices' steps (removals in the middle of the list, every slice).
        if t >= u64::from(E) {
            for _ in 0..3 {
                h = h.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let (x0, z0) = ((h >> 33) % u64::from(w), (h >> 45) % u64::from(d));
                for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (x, z) = (((x0 + dx) % u64::from(w)) as i64, ((z0 + dz) % u64::from(d)) as u32);
                    for y in 3..=9 {
                        let cmd = WorldCommand::AddWater { x, y, z, volume_m3: world.config().voxel_volume() };
                        world.apply(cmd.clone());
                        world_off.apply(cmd);
                    }
                }
            }
        }
        world.step();
        take_spread_work();
        flora.step_clocked(&mut world, 1);
        let work = take_spread_work();
        world_off.step();
        plain_run.step_clocked(&mut world_off, 1);
        let n = flora.view().stands.len() as u64;
        removed_by_steps += before.saturating_sub(n as usize);
        // A tick of the clock that stepped no slice did nothing to count.
        if work == SpreadWork::default() {
            continue;
        }
        if first {
            // The first spread step has nothing to carry: it builds the index once.
            assert_eq!(work.column_builds, 1, "tick {t}: the first step builds the index");
            first = false;
            continue;
        }
        assert_eq!(work.membership_scanned, 0, "tick {t}: the slice's stands found without a pass over the list");
        assert_eq!(work.column_builds, 0, "tick {t}: the column index carried, not rebuilt");
        assert!(work.column_repair_stands < n, "tick {t}: the repair refiled {} of {n} stands", work.column_repair_stands);
        worst_repair = worst_repair.max(work.column_repair_stands);
        ticks += 1;
        sum.column_slabs_rebuilt += work.column_slabs_rebuilt;
        sum.column_repair_stands += work.column_repair_stands;
        sum.ground_scanned += work.ground_scanned;
        sum.ground_selected += work.ground_selected;
        assert_eq!(work.reach_patch_map, 0, "no dense remap");
        assert_eq!(work.reach_builds, 0, "no whole rebuild after the first slice");
        sum.reach_patches += work.reach_patches;
        sum.reach_patch_entries += work.reach_patch_entries;
        sum.reach_patch_map += work.reach_patch_map;
        sum.reach_slot_offsets += work.reach_slot_offsets;
        sum.crowns_moved += work.crowns_moved;
    }
    assert!(ticks >= 2 * 20, "two clocks of slice steps after the first: {ticks}");
    assert!(removed_by_steps > 0, "fixture: the floods drowned stands inside slice steps");
    let n = flora.view().stands.len() as u64;
    let per = |v: u64| v as f64 / ticks as f64;
    eprintln!(
        "PLANT-SPREAD G counts per slice tick on {w}x{d}, {n} stands (were {n0}; {removed_by_steps} drowned in slice steps), {ticks} ticks:\n  \
         membership scan 0 stands (before: {n}); column index whole builds 0 (before: 1, {n} stands filed)\n  \
         column repair: {:.1} slabs of {w}, {:.1} stands refiled (worst {worst_repair})\n  \
         ground membership {:.0} probes, {:.0} selected; reach index {:.2} patches, {:.0} entries written, \
         dense map {:.0}; root slab offsets {:.0}; crowns moved {:.0}",
        per(sum.column_slabs_rebuilt),
        per(sum.column_repair_stands),
        per(sum.ground_scanned),
        per(sum.ground_selected),
        per(sum.reach_patches),
        per(sum.reach_patch_entries),
        per(sum.reach_patch_map),
        per(sum.reach_slot_offsets),
        per(sum.crowns_moved),
    );
    // The same plants, births, deaths and growth as the run that finds everything by passes.
    assert_eq!(flora.view().stands, plain_run.view().stands, "the index changes what is found, never what happens");
}
