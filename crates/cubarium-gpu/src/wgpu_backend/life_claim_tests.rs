//! RF-W5-PLANTS: **one stand a voxel**. Stands' shapes overlap (World 5's meadows expand
//! 2.6M cells into 0.69M voxels); the CPU stamp drew one claim a voxel (`Stands::place`), and
//! the expansion must too, or every overlapping cell draws and the crowns z-fight. Checked on
//! hand-built overlapping instances: at most one cell a voxel shows once changes have landed,
//! the winner is the stamp's (RF-CLAIM-ORDER: a trunk before a crown, then the stand placed
//! later by site `(x, y, z)` and face layer, whatever the slots), and a winner arriving over a
//! settled stand never leaves its voxels empty on the way. Skips with a printed reason without
//! a GPU.

use std::collections::BTreeMap;

use super::*;
use crate::plants::{cell_scale, unpack_cell};
use crate::voxel::GLOW_CELL;

fn open() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            println!("skipped: no GPU device ({e:#})");
            None
        }
    }
}

const DIMS: (u32, u32, u32) = (64, 32, 64);
const GROW: f32 = 0.5;

fn keys() -> KeyLayout {
    KeyLayout { materials: 24, bands: 4, wilt_levels: 5, warm: 23, lip_material: 22 }
}

/// A trunk 2 tall under a 5×5 crown at dy 2.
fn bush() -> Vec<ShapeCell> {
    let mut v: Vec<ShapeCell> =
        (0..2).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: (dy * 20000) as u16 }).collect();
    for dx in -2..=2 {
        for dz in -2..=2 {
            v.push(ShapeCell { offset: [dx, 2, dz], tag: 0x10, material: 2, rank: 40000 });
        }
    }
    v
}

/// A settled stand of `shape` in `slot` at `anchor`, rooted on `site` in face `layer`: the
/// stamp's order (the anchor does not enter it, so a fixture may set the two apart).
fn stand(slot: u32, shape: u32, anchor: (u32, u32, u32), site: (u32, u32, u32), layer: u32) -> GpuInstance {
    let look = pack_look(0, 0, false, false);
    GpuInstance {
        slot,
        id: split_id(0x9E37_79B9_0000_0000 | u64::from(slot)),
        anchor: pack_anchor(anchor.0, anchor.1, anchor.2),
        shape,
        prev_shape: shape,
        site: site.0 | site.2 << 16,
        bits: BIT_ALIVE | BIT_SETTLED | 4 << SPECIES_SHIFT | pack_order(site.1, layer),
        look: look | look << 8,
        fill: [FULL; LAYERS],
        prev_fill: [FULL; LAYERS],
        ..GpuInstance::default()
    }
}

fn expand(gpu: &Gpu, feed: &mut LifeFeed) -> LifeRead {
    let mut encoder = gpu.encoder("life claim test");
    feed.record_expand(gpu, &mut encoder, None).unwrap();
    // RF-OUTLINE: the crown edges over the claimed world come with the plant bytes.
    feed.record_plant_bytes(gpu, &mut encoder).unwrap();
    gpu.queue.submit([encoder.finish()]);
    let out = feed.read(gpu).unwrap();
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
    out
}

/// Each voxel's cells at clock `t`: (slot, drawn size).
fn sizes(out: &LifeRead, t: f32) -> BTreeMap<[u32; 3], Vec<(u32, f32)>> {
    let mut at: BTreeMap<[u32; 3], Vec<(u32, f32)>> = BTreeMap::new();
    let n = *out.offsets.last().unwrap() as usize;
    for c in &out.cells[..n] {
        let (xyz, slot, _, leaving, time) = unpack_cell(*c);
        at.entry(xyz).or_default().push((slot, cell_scale(t, time, leaving, GROW)));
    }
    at
}

fn setup(gpu: &Gpu) -> (LifeFeed, u32, u32) {
    let mut lib = ShapeLib::new(keys());
    let bush = lib.push(&bush(), 2, None).unwrap();
    let empty = lib.push(&[], 0, None).unwrap();
    let mut feed = LifeFeed::new(gpu, DIMS, true, &lib).unwrap();
    feed.set_timing(LifeTiming { fade_s: 2.0, grow_s: GROW, jitter: 0.0, colour_fade_s: 2.0 });
    (feed, bush, empty)
}

/// Pairs of settled bushes whose crowns overlap, and a bush whose trunk stands in another's
/// crown: every voxel shows exactly one cell, at full size. A shared crown voxel shows the
/// stand placed later in the stamp's order, by site `x`, then `y` before `z`, then face layer,
/// whichever slot is lower; a trunk shows through an earlier or later stand's crown.
#[test]
fn overlapping_stands_draw_the_later_placed_stand_a_voxel() {
    let Some(gpu) = open() else { return };
    let (mut feed, bush, _) = setup(&gpu);
    // Each bush: trunk (ax, ay..ay+2, az), crown y ay+2 over ax-2..=ax+2, az-2..=az+2.
    feed.upsert(&[
        // By x: slot 7's site is later than slot 3's.
        stand(3, bush, (20, 2, 20), (5, 9, 9), 0),
        stand(7, bush, (22, 2, 21), (6, 0, 0), 0),
        // y before z: slot 5's site (9, 3, 0) is later than slot 12's (9, 2, 60).
        stand(12, bush, (40, 2, 40), (9, 2, 60), 0),
        stand(5, bush, (42, 2, 41), (9, 3, 0), 0),
        // One site, two face layers: the plant beneath (2) is placed after the plant (0).
        stand(14, bush, (20, 2, 50), (30, 4, 30), 0),
        stand(20, bush, (21, 2, 50), (30, 4, 30), 2),
        // The earliest site of all: its trunk top (19, 4, 19) in slot 3's crown.
        stand(9, bush, (19, 3, 19), (0, 0, 0), 0),
    ]);
    let out = expand(&gpu, &mut feed);
    let at = sizes(&out, 100.0);
    for (xyz, v) in &at {
        let shown: Vec<_> = v.iter().filter(|c| c.1 > 0.0).collect();
        assert_eq!(shown.len(), 1, "one cell shows at {xyz:?}: {v:?}");
        assert_eq!(shown[0].1, 1.0, "at full size at {xyz:?}");
    }
    let winner = |xyz: [u32; 3], rivals: &[u32]| {
        let v = &at[&xyz];
        for r in rivals {
            assert!(v.iter().any(|c| c.0 == *r), "fixture: slot {r} reaches {xyz:?}");
        }
        v.iter().find(|c| c.1 > 0.0).unwrap().0
    };
    assert_eq!(winner([21, 4, 20], &[3, 7]), 7, "the later site by x");
    assert_eq!(winner([41, 4, 40], &[5, 12]), 5, "the later site by y, though its z is lower");
    assert_eq!(winner([20, 4, 50], &[14, 20]), 20, "the later face layer on one site");
    assert_eq!(winner([19, 4, 19], &[3, 9]), 9, "a trunk beats a crown placed after it");
}

/// A bush placed later in the stamp's order arriving over a settled one: while it grows, the
/// settled bush still fills the shared voxels; once it is whole the settled one has gone from
/// them (its own voxels stay); no shared voxel is ever drawn below full size.
#[test]
fn a_stand_arriving_over_another_never_leaves_a_voxel_empty() {
    let Some(gpu) = open() else { return };
    let (mut feed, bush, empty) = setup(&gpu);
    let old = stand(8, bush, (30, 2, 30), (30, 1, 30), 0);
    let mut new = stand(2, bush, (31, 2, 30), (31, 1, 30), 0);
    new.prev_shape = empty;
    new.bits &= !BIT_SETTLED;
    new.t0 = 10.0;
    feed.upsert(&[old, new]);
    let out = expand(&gpu, &mut feed);
    let shared: Vec<[u32; 3]> = sizes(&out, 0.0)
        .into_iter()
        .filter(|(_, v)| v.iter().any(|c| c.0 == 2) && v.iter().any(|c| c.0 == 8))
        .map(|(xyz, _)| xyz)
        .collect();
    assert!(!shared.is_empty(), "fixture: the bushes share voxels");
    let end = 10.0 + 2.0 + GROW + 0.1;
    let mut t = 9.0;
    while t <= end + 1.0 {
        let at = sizes(&out, t);
        for xyz in &shared {
            let biggest = at[xyz].iter().map(|c| c.1).fold(0.0f32, f32::max);
            assert!(biggest >= 0.999, "voxel {xyz:?} at t {t}: {:?}", at[xyz]);
        }
        t += 0.05;
    }
    let late = sizes(&out, end + 1.0);
    for xyz in &shared {
        let shown: Vec<_> = late[xyz].iter().filter(|c| c.1 > 0.0).collect();
        assert_eq!(shown.len(), 1, "{xyz:?}: {:?}", late[xyz]);
        assert_eq!(shown[0].0, 2, "the later stand holds {xyz:?} once whole");
    }
    // The old bush's voxels nobody else claims stay as they were.
    let own = late.iter().filter(|(_, v)| v.len() == 1 && v[0].0 == 8).count();
    assert!(own > 0 && late.iter().filter(|(_, v)| v.len() == 1 && v[0].0 == 8).all(|(_, v)| v[0].1 == 1.0));
}

/// RF-GLOW: the glow's sources per glow cell after one record of every emitting bush (all
/// rows emit `EMIT`, gain 1), with the terrain `lane` (one bit a code in `solid`) if given.
fn glow_sources(gpu: &Gpu, feed: &mut LifeFeed, lane: Option<(&wgpu::Buffer, [u32; 8])>) -> Vec<[f32; 3]> {
    let out = expand(gpu, feed);
    let mut keys = out.keys.clone();
    keys.sort_unstable();
    keys.dedup();
    let rows: Vec<_> = keys.iter().map(|&k| (k, crate::voxel::VoxelStyle { emit: EMIT, ..Default::default() })).collect();
    feed.colour_rows(&rows);
    feed.set_glow(GlowParams { gain: 1.0, reach: 1 });
    feed.set_glow_terrain(&glow_terrain_counts(DIMS, |_, _, _| false));
    let mut encoder = gpu.encoder("glow sources test");
    feed.record_expand(gpu, &mut encoder, None).unwrap();
    if let Some((lane, solid)) = lane {
        feed.record_glow_terrain(gpu, &mut encoder, lane, solid).unwrap();
    }
    feed.record_plant_bytes(gpu, &mut encoder).unwrap();
    feed.record_glow(gpu, &mut encoder, 100.0, &[1.0; 20]).unwrap();
    gpu.queue.submit([encoder.finish()]);
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
    feed.read_glow_sources(gpu).unwrap()
}

const EMIT: [f32; 4] = [0.5, 0.2, 0.05, 0.0];

/// Each glow cell's sources when every voxel in `voxels` emits [`EMIT`] once.
fn one_a_voxel(voxels: &[[u32; 3]]) -> Vec<[f32; 3]> {
    let g = (DIMS.0.div_ceil(GLOW_CELL), DIMS.1.div_ceil(GLOW_CELL), DIMS.2.div_ceil(GLOW_CELL));
    let mut want = vec![[0.0f32; 3]; (g.0 * g.1 * g.2) as usize];
    for v in voxels {
        let c = ((v[2] / GLOW_CELL * g.1 + v[1] / GLOW_CELL) * g.0 + v[0] / GLOW_CELL) as usize;
        for k in 0..3 {
            want[c][k] += EMIT[k];
        }
    }
    want
}

/// A bush's voxels at `anchor`: trunk (x, y..y+2, z), crown y+2 over x±2, z±2.
fn bush_voxels((x, y, z): (u32, u32, u32), crown: bool) -> Vec<[u32; 3]> {
    let mut v = vec![[x, y, z], [x, y + 1, z]];
    if crown {
        for dx in 0..5 {
            for dz in 0..5 {
                v.push([x + dx - 2, y + 2, z + dz - 2]);
            }
        }
    }
    v
}

fn assert_sources(got: &[[f32; 3]], want: &[[f32; 3]]) {
    assert_eq!(got.len(), want.len());
    for (c, (a, b)) in got.iter().zip(want).enumerate() {
        assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1e-3), "glow cell {c}: sources {a:?}, one a voxel {b:?}");
    }
}

/// RF-GLOW: **a voxel's claim emits once.** Two settled emitting bushes on one anchor share
/// every voxel; the glow's sources are one emitter a voxel, as the CPU stamp's one owner a
/// voxel gives them, not two (the loser drawn at size 0 put its light in as well).
#[test]
fn overlapping_emitting_stands_light_the_glow_once_a_voxel() {
    let Some(gpu) = open() else { return };
    let (mut feed, bush, _) = setup(&gpu);
    feed.upsert(&[stand(3, bush, (20, 2, 20), (5, 0, 5), 0), stand(7, bush, (20, 2, 20), (6, 0, 5), 0)]);
    let got = glow_sources(&gpu, &mut feed, None);
    assert_sources(&got, &one_a_voxel(&bush_voxels((20, 2, 20), true)));
}

/// RF-GLOW: **no light from inside solid terrain.** A bush whose crown layer (y 4) the terrain
/// lane makes solid: only its two trunk voxels emit, as the CPU stamp (which holds nothing in
/// solid terrain) has it; with no lane bound, all 27 do.
#[test]
fn an_emitting_cell_inside_solid_terrain_lights_nothing() {
    let Some(gpu) = open() else { return };
    let (w, h, d) = DIMS;
    let mut words = vec![0u32; (w * h * d) as usize];
    for z in 0..d {
        for x in 0..w {
            words[((z * h + 4) * w + x) as usize] = 1;
        }
    }
    let lane = filled(&gpu, "glow lane", bytemuck::cast_slice(&words), wgpu::BufferUsages::STORAGE).unwrap();
    let mut solid = [0u32; 8];
    solid[0] = 1 << 1;
    let (mut feed, bush, _) = setup(&gpu);
    feed.upsert(&[stand(3, bush, (20, 2, 20), (5, 0, 5), 0)]);
    let open_sources = glow_sources(&gpu, &mut feed, None);
    assert_sources(&open_sources, &one_a_voxel(&bush_voxels((20, 2, 20), true)));
    let buried = glow_sources(&gpu, &mut feed, Some((&lane, solid)));
    assert_sources(&buried, &one_a_voxel(&bush_voxels((20, 2, 20), false)));
}
