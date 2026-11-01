//! RF-OUTLINE: **crown edges over the claimed world**. The CPU encoder outlines a crown cell
//! toward world -x or +x unless the voxel there holds a crown of the same style, from any stand
//! (`Stands::crown_continues`, `Part::same_crown`); a model stand's style is one per colour key.
//! Checked on hand-built stands side by side: no edge between two stands of one key, an edge
//! toward another key or a trunk, and an edge toward a neighbour of the key that arrives, is
//! covered while it arrives, or leaves, drawn as the emitter table fades it (CELL-SHRINK), with
//! no step on the way. Skips with a printed reason without a GPU.

use super::*;
use crate::plants::unpack_cell;
use crate::voxel::{EMIT_PROBE, edge_share_of, emit_hash};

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
const FADE: f32 = 2.0;
/// Crown cells sit at this height: anchors at y 2, crowns at dy 2.
const Y: u32 = 4;
const Z: u32 = 20;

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

/// A settled bush in `slot` at `anchor` (site order by `site_x`), wilted `wilt`.
fn stand(slot: u32, shape: u32, anchor: (u32, u32, u32), site_x: u32, wilt: u8) -> GpuInstance {
    let look = pack_look(wilt, 0, false, false);
    GpuInstance {
        slot,
        id: split_id(0x51ED_0000_0000_0000 | u64::from(slot)),
        anchor: pack_anchor(anchor.0, anchor.1, anchor.2),
        shape,
        prev_shape: shape,
        site: site_x | anchor.2 << 16,
        bits: BIT_ALIVE | BIT_SETTLED | 4 << SPECIES_SHIFT | pack_order(1, 0),
        look: look | look << 8,
        fill: [FULL; LAYERS],
        prev_fill: [FULL; LAYERS],
        ..GpuInstance::default()
    }
}

/// `r` arriving from nothing (the `empty` shape) from `t0`.
fn arriving(mut r: GpuInstance, empty: u32, t0: f32) -> GpuInstance {
    r.prev_shape = empty;
    r.bits &= !BIT_SETTLED;
    r.t0 = t0;
    r
}

fn setup(gpu: &Gpu) -> (LifeFeed, u32, u32) {
    let mut lib = ShapeLib::new(keys());
    let bush = lib.push(&bush(), 2, None).unwrap();
    let empty = lib.push(&[], 0, None).unwrap();
    let mut feed = LifeFeed::new(gpu, DIMS, true, &lib).unwrap();
    feed.set_timing(LifeTiming { fade_s: FADE, grow_s: GROW, jitter: 0.0, colour_fade_s: 2.0 });
    (feed, bush, empty)
}

fn expand(gpu: &Gpu, feed: &mut LifeFeed) -> LifeRead {
    let mut encoder = gpu.encoder("life outline test");
    feed.record_expand(gpu, &mut encoder, None).unwrap();
    feed.record_plant_bytes(gpu, &mut encoder).unwrap();
    gpu.queue.submit([encoder.finish()]);
    let out = feed.read(gpu).unwrap();
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
    out
}

/// The shown cell's glyph at `(x, Y, Z)` (the one cell not leaving), as the plant pass reads
/// it from the cell word; the voxel's bin entry (the volume's texel) must say the same.
fn glyph(out: &LifeRead, x: u32) -> u32 {
    let n = *out.offsets.last().unwrap() as usize;
    let mut found = None;
    for (i, c) in out.cells[..n].iter().enumerate() {
        let (xyz, _, _, leaving, _) = unpack_cell(*c);
        if xyz == [x, Y, Z] && !leaving {
            assert!(found.is_none(), "one live cell at x {x}");
            found = Some(i);
        }
    }
    let i = found.unwrap_or_else(|| panic!("a live cell at x {x}"));
    let g = (out.cells[i][3] >> 27) & 3;
    let e = out.bin_cells.iter().find(|e| e[2] as usize == i).expect("the cell is binned");
    assert_eq!((e[1] >> 3) & 3, g, "the bin entry carries the cell's edges at x {x}");
    g
}

/// The table entry `world.wgsl`'s `cellEntry` finds for texture index `cell`.
fn entry(table: &[[u32; 4]], cap: u32, cell: u32) -> Option<[u32; 4]> {
    if cap == 0 {
        return None;
    }
    let key = cell + 1;
    let mut h = emit_hash(key, cap) as usize;
    for _ in 0..EMIT_PROBE {
        if table[h][0] == key {
            return Some(table[h]);
        }
        if table[h][0] == 0 {
            return None;
        }
        h = (h + 1) & (cap as usize - 1);
    }
    None
}

/// How much of the right (+x) outline of crown cell `(x, Y, Z)` is drawn at `clock`: none
/// where its glyph is closed, else the emitter table's share (`world.wgsl`'s `crownEdge`: 1
/// with no entry).
fn right_edge(gpu: &Gpu, feed: &mut LifeFeed, out: &LifeRead, x: u32, clock: f32) -> f32 {
    if glyph(out, x) & 2 == 0 {
        return 0.0;
    }
    let mut encoder = gpu.encoder("life outline table");
    let e = feed.record_emit_table(gpu, &mut encoder, clock).unwrap();
    gpu.queue.submit([encoder.finish()]);
    let table = feed.read_emit_table(gpu, e.cap).unwrap();
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
    let cell = (Z * DIMS.1 + Y) * DIMS.0 + x;
    entry(&table, e.cap, cell).map_or(1.0, |w| edge_share_of(w[3], 1))
}

/// Two settled bushes of one key whose crowns meet along x (x 18..=22 and 23..=27): no edge
/// between them, from either side, and an edge where the pair ends. A lone bush is edged
/// both ways at the ends of its crown.
#[test]
fn adjacent_stands_of_one_style_draw_no_edge_between_them() {
    let Some(gpu) = open() else { return };
    let (mut feed, bush, _) = setup(&gpu);
    feed.upsert(&[stand(3, bush, (20, 2, Z), 20, 1), stand(4, bush, (25, 2, Z), 25, 1), stand(5, bush, (40, 2, Z), 40, 1)]);
    let out = expand(&gpu, &mut feed);
    assert_eq!(glyph(&out, 18), 1, "open toward -x where the pair begins");
    assert_eq!(glyph(&out, 20), 0, "inside the first crown");
    assert_eq!(glyph(&out, 22), 0, "the first crown's last cell: the second stand goes on");
    assert_eq!(glyph(&out, 23), 0, "the second crown's first cell: the first stand goes on");
    assert_eq!(glyph(&out, 27), 2, "open toward +x where the pair ends");
    assert_eq!(glyph(&out, 38), 1, "a lone crown's first cell");
    assert_eq!(glyph(&out, 42), 2, "a lone crown's last cell");
}

/// Beside a crown: a crown of another key (another wilt) shows the edge on both sides; a
/// trunk shows it on the crown's side, and a crown across the x seam continues it.
#[test]
fn another_style_or_a_trunk_beside_a_crown_draws_the_edge() {
    let Some(gpu) = open() else { return };
    let (mut feed, bush, _) = setup(&gpu);
    feed.upsert(&[
        stand(3, bush, (20, 2, Z), 20, 1),
        stand(4, bush, (25, 2, Z), 25, 3),
        // A bush rooted a cell higher at x 45: its trunk (45, 3..=4) stands beside the crown
        // cell (44, 4) of the bush at x 42.
        stand(5, bush, (42, 2, Z), 42, 1),
        stand(6, bush, (45, 3, Z), 45, 1),
        // Across the x seam: crowns over x 62, 63 and 0..=2 (anchor 0) meet x 61..=63's.
        stand(7, bush, (0, 2, Z), 0, 1),
        stand(8, bush, (59, 2, Z), 59, 1),
    ]);
    let out = expand(&gpu, &mut feed);
    assert_eq!(glyph(&out, 22), 2, "toward another key");
    assert_eq!(glyph(&out, 23), 1, "and back from it");
    assert_eq!(glyph(&out, 44), 2, "toward a trunk");
    assert_eq!(glyph(&out, 61) & 2, 0, "the crown goes on across the seam (x 61 to 62)");
    assert_eq!(glyph(&out, 2), 2, "the seam's crown ends at x 2");
    assert_eq!(glyph(&out, 57), 1, "the other ends at x 57");
}

/// "Nothing pops": the right edge of crown cell x 22 of a settled bush, sampled every 0.05 s,
/// moves by at most a smoothstep's step while a bush of its key arrives beside it (from fully
/// drawn to none), after the arrival settles (none, closed), and while that bush leaves
/// (none to fully drawn). A bush of its key arriving over one that already closed the edge
/// keeps it closed all along.
#[test]
fn a_neighbour_of_the_style_arriving_or_leaving_moves_the_edge_without_a_pop() {
    let Some(gpu) = open() else { return };
    // A smoothstep over `GROW` moves at most 1.5 / GROW a second.
    let step = 0.05f32;
    let most = 1.5 / GROW * step + 0.02;
    let sweep = |feed: &mut LifeFeed, out: &LifeRead, from: f32, to: f32, seen: &mut Vec<(f32, f32)>| {
        let mut t = from;
        while t <= to {
            seen.push((t, right_edge(&gpu, feed, out, 22, t)));
            t += step;
        }
    };
    let smooth = |seen: &[(f32, f32)], what: &str| {
        for w in seen.windows(2) {
            assert!((w[1].1 - w[0].1).abs() <= most, "{what}: edge {:?} -> {:?}", w[0], w[1]);
        }
    };

    // Arrival, then settle, then leave.
    let (mut feed, bush, empty) = setup(&gpu);
    let a = stand(3, bush, (20, 2, Z), 20, 1);
    let b = stand(4, bush, (25, 2, Z), 25, 1);
    feed.upsert(&[a]);
    let out = expand(&gpu, &mut feed);
    let mut seen = vec![(9.0, right_edge(&gpu, &mut feed, &out, 22, 9.0))];
    assert_eq!(seen[0].1, 1.0, "alone, the edge is drawn whole");
    let t0 = 10.0;
    feed.upsert(&[arriving(b, empty, t0)]);
    let out = expand(&gpu, &mut feed);
    sweep(&mut feed, &out, 9.0, t0 + FADE, &mut seen);
    assert!(seen.iter().any(|s| s.1 > 0.0 && s.1 < 1.0), "fixture: the edge passes through a part");
    feed.expire(t0 + FADE + 0.01);
    assert_eq!(feed.changing(), 0, "the arrival settled");
    let out = expand(&gpu, &mut feed);
    assert_eq!(glyph(&out, 22), 0, "settled, the stands are one canopy");
    sweep(&mut feed, &out, t0 + FADE + 0.01, t0 + FADE + 0.2, &mut seen);
    smooth(&seen, "arriving");
    assert_eq!(seen.last().unwrap().1, 0.0);

    let t1 = 20.0;
    feed.leave(&[4], t1);
    let out = expand(&gpu, &mut feed);
    let mut gone = vec![];
    sweep(&mut feed, &out, t1 - 0.5, t1 + FADE + 0.1, &mut gone);
    smooth(&gone, "leaving");
    assert_eq!(gone[0].1, 0.0, "closed until it starts to leave");
    assert!(gone.last().unwrap().1 >= 0.99, "drawn whole once it has gone: {:?}", gone.last());

    // Covered: c (settled, key of a) closes the edge; b, placed later, arrives over c's voxels.
    let (mut feed, bush, empty) = setup(&gpu);
    let a = stand(3, bush, (20, 2, Z), 20, 1);
    let c = stand(5, bush, (25, 2, Z), 24, 1);
    let b = stand(4, bush, (25, 2, Z), 26, 1);
    feed.upsert(&[a, c]);
    let out = expand(&gpu, &mut feed);
    assert_eq!(glyph(&out, 22), 0, "fixture: c closes the edge");
    feed.upsert(&[arriving(b, empty, t0)]);
    let out = expand(&gpu, &mut feed);
    let mut covered = vec![];
    sweep(&mut feed, &out, 9.0, t0 + FADE, &mut covered);
    assert!(covered.iter().all(|s| s.1 <= 0.01), "c covers until b is whole: {covered:?}");
}
