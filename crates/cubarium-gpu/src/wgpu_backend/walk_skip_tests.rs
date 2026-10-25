//! WALK-SKIP on the CPU: the skip never starts a ray past the first slab whose cells the plain
//! walk would read anything in, and the map's partial rebuilds follow edits.
use super::*;
use crate::voxel::{BrickOwed, PART_TRUNK, VoxelStaging, write_upload};

#[derive(Clone)]
struct World {
    w: u32,
    h: u32,
    d: u32,
    cells: Vec<VoxelTexel>,
}

impl World {
    fn new(w: u32, h: u32, d: u32) -> World {
        World { w, h, d, cells: vec![VoxelTexel::default(); (w * h * d) as usize] }
    }
    fn set(&mut self, x: u32, y: u32, z: u32, t: VoxelTexel) {
        self.cells[VoxelStaging::index(self.w, self.h, x, y, z)] = t;
    }
    fn get(&self, x: u32, y: u32, z: u32) -> VoxelTexel {
        self.cells[VoxelStaging::index(self.w, self.h, x, y, z)]
    }
}

fn rock() -> VoxelTexel {
    VoxelTexel::pack(2, 0, 0.0, true, 0.0, 0)
}
fn water() -> VoxelTexel {
    VoxelTexel::pack(0, 0, 0.6, false, 0.0, 0)
}
fn trunk() -> VoxelTexel {
    VoxelTexel::pack(0, PART_TRUNK, 0.0, true, 0.0, 3)
}
/// A latticevine curtain cell: material 0, part 0, kind 1 in the glyph bits.
fn vine() -> VoxelTexel {
    VoxelTexel([1 << 5, 0x21, 0x07, 0])
}

/// The slab the plain walk first reads a non-empty cell in along ray `k` of column `x`, or the
/// slab its loop ends at: the walk's own reads (`voxel_main.wgsl`), the band's cell and, in
/// the band's bottom `rise` rows, the cell below it.
fn first_touch(world: &World, s: u32, rise: u32, x: u32, k: i32) -> i32 {
    let (s, rise, h) = (s as i32, rise as i32, world.h as i32);
    let full = |y: i32, z: i32| world.get(x, y as u32, z as u32).0 != [0; 4];
    for z in 0..world.d as i32 {
        let q = k - z * rise;
        if q < 0 {
            return z;
        }
        let level = q / s;
        let r = q - level * s;
        if level < h && full(level, z) {
            return z;
        }
        let below = level - 1;
        if r < rise && below >= 0 && below < h && full(below, z) {
            return z;
        }
    }
    world.d as i32
}

/// Every ray of every column: the skip starts at or before the first touched slab (what keeps
/// the picture), and where the ray's column is empty all the way exactly where the plain loop
/// ends. Returns how many slabs it skipped and how many the exact first touch would have.
fn check(world: &World, s: u32, rise: u32) -> (u64, u64) {
    let map = build_map(&world.cells, world.w, world.h, world.d);
    let top_k = (world.h * s + world.d * rise) as i32 + 4;
    let (mut skipped, mut exact) = (0, 0);
    for x in 0..world.w {
        for k in -3..top_k {
            let start = walk_start(&map, world.w, world.d, s, rise, x, k);
            let touch = first_touch(world, s, rise, x, k);
            assert!(start <= touch, "x {x} k {k}: starts at {start}, past the first touched slab {touch}");
            let end = if k < 0 { 0 } else { (world.d as i32).min(k / rise as i32 + 1) };
            let empty = (0..world.d).all(|z| (0..world.h).all(|y| world.get(x, y, z).0 == [0; 4]));
            if empty {
                assert_eq!(start, end, "x {x} k {k}: nothing to meet, so the loop's own end");
            }
            skipped += start as u64;
            exact += touch as u64;
        }
    }
    (skipped, exact)
}

/// Rolling ground, low at the front and high at the back (the landform rule), every column
/// floored. 20 × 24 × 20 leaves a partial brick in x and a partial block in z.
fn ground() -> World {
    ground_of(20)
}

fn ground_of(width: u32) -> World {
    let mut w = World::new(width, 24, 20);
    for x in 0..w.w {
        for z in 0..w.d {
            let top = 1 + (z / 2 + (x * 7 % 5)).min(w.h - 2);
            for y in 0..top {
                w.set(x, y, z, rock());
            }
        }
    }
    w
}

const PROJECTIONS: [(u32, u32); 4] = [(4, 2), (7, 3), (5, 5), (14, 7)];

#[test]
fn on_floored_ground_the_skip_starts_on_the_first_touched_slab() {
    let world = ground();
    for (s, rise) in PROJECTIONS {
        let (skipped, exact) = check(&world, s, rise);
        // A floored heightfield's column height is exactly what the ray meets.
        assert_eq!(skipped, exact, "s {s} rise {rise}");
        assert!(skipped > 0);
    }
}

#[test]
fn overhangs_arches_water_plants_and_vines_are_never_skipped() {
    let mut world = ground();
    // An overhang: a shelf over open air, in front of lower ground.
    for x in 3..9 {
        for z in 2..6 {
            world.set(x, 17, z, rock());
            world.set(x, 18, z, rock());
        }
    }
    // An arch: two pillars and a lintel, with air under it.
    for y in 0..14 {
        world.set(12, y, 4, rock());
        world.set(15, y, 4, rock());
    }
    for x in 12..16 {
        world.set(x, 14, 4, rock());
    }
    for x in 13..15 {
        for y in 1..14 {
            world.set(x, y, 4, VoxelTexel::default());
        }
    }
    // Water standing over ground, a pool's surface and a fall in the air.
    for x in 0..6 {
        for y in 2..5 {
            world.set(x, y, 1, water());
        }
    }
    for y in 6..20 {
        world.set(10, y, 0, water());
    }
    // A trunk and a vine curtain in open air, and a texel with one byte set.
    for y in 12..20 {
        world.set(17, y, 2, trunk());
    }
    world.set(18, 21, 1, vine());
    world.set(19, 22, 0, VoxelTexel([0, 0, 0, 1]));
    for (s, rise) in PROJECTIONS {
        let (skipped, _) = check(&world, s, rise);
        assert!(skipped > 0, "s {s} rise {rise}: the skip skips");
    }
}

#[test]
fn sparse_worlds_never_start_past_a_touched_slab() {
    // Deterministic sparse worlds: single cells and short stacks anywhere.
    let mut seed = 0x9e37_79b9_u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..6 {
        let mut world = World::new(17, 19, 13);
        for _ in 0..60 {
            let (x, y, z) = (next() % world.w, next() % world.h, next() % world.d);
            let t = [rock(), water(), trunk(), vine()][(next() % 4) as usize];
            for dy in 0..(next() % 4) {
                if y + dy < world.h {
                    world.set(x, y + dy, z, t);
                }
            }
        }
        for (s, rise) in PROJECTIONS {
            check(&world, s, rise);
        }
    }
}

#[test]
fn an_empty_world_starts_every_ray_where_its_loop_ends() {
    let world = World::new(9, 10, 11);
    let map = build_map(&world.cells, world.w, world.h, world.d);
    assert!(map.iter().all(|&t| t == 0));
    for k in -2..80 {
        let end = if k < 0 { 0 } else { 11.min(k / 3 + 1) };
        assert_eq!(walk_start(&map, 9, 11, 6, 3, 4, k), end, "k {k}");
    }
}

/// The volume edited between two uploads (a column raised, one dug, a cell of water dropped
/// in, the last column at the ring's seam): rebuilding only the footprints of the bricks the
/// upload carries leaves the map the whole rebuild of the edited volume.
#[test]
fn a_partial_rebuild_over_the_carried_bricks_follows_edits() {
    let before = ground_of(40);
    let mut after = before.clone();
    for y in 0..22 {
        after.set(6, y, 9, rock());
    }
    for y in 0..before.h {
        after.set(11, y, 17, VoxelTexel::default());
    }
    after.set(2, 20, 3, water());
    for y in 18..23 {
        after.set(39, y, 19, trunk());
    }
    let (w, h, d) = (before.w, before.h, before.d);
    let mut map = build_map(&before.cells, w, h, d);
    let mut owed = BrickOwed::new(w, h, d);
    let (mut voxels, mut carried) = (Vec::new(), Carried::default());
    write_upload(&before.cells, w, h, d, &owed, &mut voxels, &mut carried);
    owed.taken(&carried);
    for (i, (a, b)) in before.cells.iter().zip(&after.cells).enumerate() {
        if a != b {
            let i = i as u32;
            let (x, y, z) = (i % w, (i / w) % h, i / (w * h));
            owed.mark(crate::voxel::brick_of(w, h, x, y, z));
        }
    }
    write_upload(&after.cells, w, h, d, &owed, &mut voxels, &mut carried);
    assert!(!carried.full, "a brick upload");
    let list = footprints(&carried, w, h, d);
    assert!(list.len() < all_footprints(w, d).len(), "only some footprints");
    update_map(&mut map, &after.cells, w, h, d, &list);
    assert_eq!(map, build_map(&after.cells, w, h, d));
    // A whole-volume upload lists every footprint.
    carried.full = true;
    assert_eq!(footprints(&carried, w, h, d), all_footprints(w, d));
}

#[test]
fn footprints_are_each_brick_column_once() {
    let (w, h, d) = (20, 24, 20);
    let (bw, bh, _) = brick_dims(w, h, d);
    // Three bricks stacked in one column, and one elsewhere.
    let at = |bx: u32, by: u32, bz: u32| (bz * bh + by) * bw + bx;
    let carried = Carried { full: false, bricks: vec![at(2, 0, 1), at(2, 2, 1), at(0, 1, 0), at(2, 1, 1)] };
    assert_eq!(footprints(&carried, w, h, d), vec![0, 2 | 1 << 16]);
    assert_eq!(all_footprints(w, d).len(), (bw * d.div_ceil(BRICK)) as usize);
    assert_eq!(map_words(w, d), (w * d + w * 3) as usize);
}

#[test]
fn the_map_pass_validates() {
    let source = include_str!("../../shaders/walk_skip.wgsl");
    let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(module.entry_points[0].workgroup_size, [BLOCK, BLOCK, 1], "a footprint a workgroup");
}
