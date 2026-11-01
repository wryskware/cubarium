//! RF-LIFE checkpoint 2: the lifecycle of plant instances on the GPU. A change between a
//! record's previous and current state makes exactly the cells only the current keeps
//! arrive and exactly those only the previous kept leave (drawn, binned at priority 2), each
//! timed by its grow rank after `t0`; a stand that leaves draws all its cells leaving and its
//! slot is freed once the window has passed; a colour fade runs continuously from the old
//! row to the new on an explicit clock and ends on the new row. Expectations come from the
//! same feed's settled expansions of each state (whose exactness against the CPU stamp the
//! `it` suite checks), not from pinned outputs. Skips with a printed reason without a GPU.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::plants::{SETTLED, unpack_cell};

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

fn keys() -> KeyLayout {
    KeyLayout {
        materials: 24,
        bands: 4,
        wilt_levels: 5,
        warm: 23,
        lip_material: 22,
    }
}

/// A trunk 3 tall, a 9×9 layer-0 crown at dy 3 and a 9×9 layer-1 crown at dy 4 (the second
/// shifted by `shift` along x), each cell ranked by its height.
fn tree(shift: i32) -> Vec<ShapeCell> {
    let rank = |dy: i32| (dy * 65535 / 4) as u16;
    let mut v: Vec<ShapeCell> = (0..3)
        .map(|dy| ShapeCell {
            offset: [0, dy, 0],
            tag: 0x00,
            material: 1,
            rank: rank(dy),
        })
        .collect();
    for (layer, dy, sx) in [(0u8, 3, 0), (1, 4, shift)] {
        for dx in -4..=4 {
            for dz in -4..=4 {
                v.push(ShapeCell {
                    offset: [dx + sx, dy, dz],
                    tag: 0x10 | layer,
                    material: 2 + layer,
                    rank: rank(dy),
                });
            }
        }
    }
    v
}

const SLOT: u32 = 5;
const ANCHOR: (u32, u32, u32) = (20, 2, 30);

fn record(shape: u32, fill: [f64; 2], wilt: u8) -> GpuInstance {
    let f = [fill_q24(fill[0]), fill_q24(fill[1]), FULL, FULL];
    let look = pack_look(wilt, 0, false, false);
    GpuInstance {
        slot: SLOT,
        id: split_id(0x1234_5678_9ABC_DEF0),
        anchor: pack_anchor(ANCHOR.0, ANCHOR.1, ANCHOR.2),
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE | 2 | 4 << SPECIES_SHIFT,
        look: look | look << 8,
        fill: f,
        prev_fill: f,
        ..GpuInstance::default()
    }
}

/// `to` with `from`'s state as its previous one, changing from `t0`.
fn changing(from: &GpuInstance, to: &GpuInstance, t0: f32) -> GpuInstance {
    GpuInstance {
        prev_shape: from.shape,
        prev_fill: from.fill,
        prev_accent: from.accent,
        look: (to.look & 0xFF) | (from.look & 0xFF) << 8,
        t0,
        ..*to
    }
}

fn feed(gpu: &Gpu, lib: &ShapeLib, timing: LifeTiming) -> LifeFeed {
    let mut f = LifeFeed::new(gpu, DIMS, true, lib).unwrap();
    f.set_timing(timing);
    f
}

fn expand(gpu: &Gpu, feed: &mut LifeFeed) -> LifeRead {
    let mut encoder = gpu.encoder("life cycle test");
    feed.record_expand(gpu, &mut encoder, None).unwrap();
    gpu.queue.submit([encoder.finish()]);
    let out = feed.read(gpu).unwrap();
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
    out
}

/// One drawn cell: whether it leaves, its time, its glyph, and its bin entry's priority and
/// leaving bit.
#[derive(Clone, Copy, Debug)]
struct Seen {
    leaving: bool,
    time: f32,
    glyph: u32,
    priority: u32,
    bin_leaving: bool,
    key: u32,
    prev_key: u32,
}

fn cells(out: &LifeRead, slot: u32) -> BTreeMap<(u32, u32, u32), Seen> {
    let mut bins = BTreeMap::new();
    for e in &out.bin_cells {
        bins.insert(e[2] as usize, *e);
    }
    let (a, b) = (out.offsets[slot as usize] as usize, out.offsets[slot as usize + 1] as usize);
    let mut seen = BTreeMap::new();
    for i in a..b {
        let (xyz, plant, _, leaving, time) = unpack_cell(out.cells[i]);
        assert_eq!(plant, slot);
        let e = bins[&i];
        let fresh = seen.insert(
            (xyz[0], xyz[1], xyz[2]),
            Seen {
                leaving,
                time,
                glyph: (e[1] >> 3) & 7,
                priority: (e[0] >> 9) & 7,
                bin_leaving: e[1] >> 24 & 1 != 0,
                key: out.keys[i],
                prev_key: out.prev_keys[i],
            },
        );
        assert!(fresh.is_none(), "cell {xyz:?} drawn once");
    }
    seen
}

fn set(m: &BTreeMap<(u32, u32, u32), Seen>) -> BTreeSet<(u32, u32, u32)> {
    m.keys().copied().collect()
}

fn timing() -> LifeTiming {
    LifeTiming {
        fade_s: 2.0,
        grow_s: 0.5,
        jitter: 0.0,
        colour_fade_s: 1.0,
    }
}

/// A fill change (layer 0 up, layer 1 down) on one shape, and a shape change on another:
/// exactly the dropped cells leave and the new ones arrive, the rest stand; leaving cells
/// are binned at priority 2; with no jitter each cell's moment is its rank's place in the
/// window (leaving in reverse); a crown cell keeps its edge toward a neighbour still
/// arriving. Expiry then settles the record to its new state.
#[test]
fn a_change_makes_exactly_the_dropped_cells_leave_and_the_new_ones_arrive() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let b = lib.push(&tree(2), 4, None).unwrap();
    let t = timing();
    let window = t.fade_s - t.grow_s;
    for (from, to) in [
        (record(a, [0.3, 0.8], 1), record(a, [0.8, 0.3], 1)),
        (record(a, [0.6, 0.6], 1), record(b, [0.6, 0.6], 1)),
    ] {
        let mut f = feed(&gpu, &lib, t);
        f.upsert(&[from]);
        let old = cells(&expand(&gpu, &mut f), SLOT);
        f.upsert(&[to]);
        let new = cells(&expand(&gpu, &mut f), SLOT);
        assert!(old.values().chain(new.values()).all(|s| !s.leaving && s.time == SETTLED));
        let (was, now) = (set(&old), set(&new));
        let arriving: BTreeSet<_> = now.difference(&was).copied().collect();
        let leaving: BTreeSet<_> = was.difference(&now).copied().collect();
        assert!(!arriving.is_empty() && !leaving.is_empty(), "the case moves both ways");

        let t0 = 7.0;
        f.upsert(&[changing(&from, &to, t0)]);
        let bound = f.cell_bound();
        let out = expand(&gpu, &mut f);
        let mid = cells(&out, SLOT);
        assert!(u64::from(*out.offsets.last().unwrap()) <= bound, "within the bound");
        assert_eq!(set(&mid), was.union(&now).copied().collect(), "old and new cells drawn");
        for (xyz, s) in &mid {
            let dy = xyz.1 as i32 - ANCHOR.1 as i32;
            let rank = (dy * 65535 / 4) as f32 / 65535.0;
            if leaving.contains(xyz) {
                assert!(s.leaving && s.bin_leaving && s.priority == 2, "{xyz:?} leaves");
                assert!((s.time - (t0 + window * (1.0 - rank))).abs() < 1e-4, "{xyz:?} at {}", s.time);
                assert_eq!(s.glyph, old[xyz].glyph, "a leaving cell keeps its old edges");
                assert_eq!(s.key, old[xyz].key, "drawn in its old colours");
            } else if arriving.contains(xyz) {
                assert!(!s.leaving && !s.bin_leaving && s.priority == 1, "{xyz:?} arrives");
                assert!((s.time - (t0 + window * rank)).abs() < 1e-4, "{xyz:?} at {}", s.time);
            } else {
                assert!(!s.leaving && s.priority == 1 && s.time == SETTLED, "{xyz:?} stays");
                assert_eq!(s.prev_key, old[xyz].key, "it fades from its old key");
                assert_eq!(s.key, new[xyz].key, "to its new one");
            }
            // CELL-SHRINK: an edge toward an arriving neighbour of the same layer stays drawn.
            if !leaving.contains(xyz) && dy >= 3 {
                let (x, y, z) = *xyz;
                for (bit, nx) in [(1, x - 1), (2, x + 1)] {
                    let n = (nx, y, z);
                    let joined = now.contains(&n) && !arriving.contains(&n);
                    assert_eq!(s.glyph & bit != 0, !joined, "{xyz:?} toward x {nx}");
                }
            }
        }

        // Expiry settles it: what stands is the new state, nothing changing.
        assert_eq!(f.expire(t0 + t.window() - 0.01), Vec::<u32>::new());
        assert_eq!(f.changing(), 1);
        assert_eq!(f.expire(t0 + t.window()), Vec::<u32>::new(), "a settle frees nothing");
        assert_eq!(f.changing(), 0);
        let after = cells(&expand(&gpu, &mut f), SLOT);
        assert_eq!(set(&after), now);
        assert!(after.values().all(|s| !s.leaving && s.time == SETTLED));
    }
}

/// A stand that leaves draws every cell it showed leaving (priority 2 in the bins); its slot
/// stays until the window has passed and is then freed and draws nothing.
#[test]
fn a_stand_that_leaves_fades_whole_and_its_slot_is_freed_after_the_window() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let t = timing();
    let mut f = feed(&gpu, &lib, t);
    f.upsert(&[record(a, [0.7, 0.4], 2)]);
    let before = cells(&expand(&gpu, &mut f), SLOT);
    let t0 = 3.5;
    f.leave(&[SLOT], t0);
    let out = expand(&gpu, &mut f);
    let gone = cells(&out, SLOT);
    assert_eq!(set(&gone), set(&before), "every cell it showed");
    for (xyz, s) in &gone {
        assert!(s.leaving && s.bin_leaving && s.priority == 2, "{xyz:?} leaves");
        assert!(s.time >= t0 && s.time <= t0 + t.fade_s - t.grow_s, "{xyz:?} at {}", s.time);
        assert_eq!(s.key, before[xyz].key);
    }
    assert_eq!(f.expire(t0 + t.window() - 0.01), Vec::<u32>::new(), "not yet");
    assert!(f.record(SLOT).alive());
    assert_eq!(f.expire(t0 + t.window()), vec![SLOT], "freed after the window");
    assert!(!f.record(SLOT).alive());
    let out = expand(&gpu, &mut f);
    assert!(cells(&out, SLOT).is_empty(), "a freed slot draws nothing");
    assert_eq!(*out.bin_offsets.last().unwrap(), 0, "and bins nothing");
}

fn row(seed: u32) -> VoxelStyle {
    let c = |k: u32| ((seed.wrapping_mul(2654435761).wrapping_add(k * 40503)) % 1000) as f32 / 1000.0;
    VoxelStyle {
        wood: [c(0), c(1), c(2), 3.0],
        crown: [c(3), c(4), c(5), 0.0],
        heart: [c(6), c(7), c(8), 0.0],
        emit: [c(9), c(10), c(11), 0.0],
    }
}

fn rgb(s: &VoxelStyle) -> [f32; 12] {
    let mut o = [0.0; 12];
    for (k, v) in [s.wood, s.crown, s.heart, s.emit].iter().enumerate() {
        o[k * 3..k * 3 + 3].copy_from_slice(&v[..3]);
    }
    o
}

/// A colour state change (wilt 0 to 3): every standing cell's row runs in a straight,
/// continuous line from its old key's row (before and at `t0`) to its new key's (from
/// `t0 + colour_fade_s` on, exactly), on the clock the caller gives; its alphas are the new
/// row's throughout.
#[test]
fn a_colour_fade_is_continuous_and_ends_on_the_new_row() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let t = timing();
    let mut f = feed(&gpu, &lib, t);
    let (from, to) = (record(a, [1.0, 1.0], 0), record(a, [1.0, 1.0], 3));
    f.upsert(&[from]);
    let old = cells(&expand(&gpu, &mut f), SLOT);
    let t0 = 100.0;
    f.upsert(&[changing(&from, &to, t0)]);
    let out = expand(&gpu, &mut f);
    let mid = cells(&out, SLOT);
    let keys: BTreeSet<u32> = mid.values().flat_map(|s| [s.key, s.prev_key]).collect();
    // Old rows have alpha 3 in wood, new ones 5, so the alphas tell which row is shown.
    let olds: BTreeSet<u32> = old.values().map(|s| s.key).collect();
    f.colour_rows(
        &keys
            .iter()
            .map(|&k| {
                let mut r = row(k);
                if !olds.contains(&k) {
                    r.wood[3] = 5.0;
                }
                (k, r)
            })
            .collect::<Vec<_>>(),
    );
    expand(&gpu, &mut f);
    let fading: Vec<usize> = (0..out.keys.len()).filter(|&i| out.keys[i] != out.prev_keys[i]).collect();
    assert!(!fading.is_empty(), "the foliage fades");
    let at = |now: f32| f.resolve_colours(&gpu, now).unwrap();
    let start = at(t0);
    let end = at(t0 + t.colour_fade_s);
    let later = at(t0 + 50.0);
    let before = at(t0 - 5.0);
    for i in 0..out.keys.len() {
        let (k, pk) = (out.keys[i], out.prev_keys[i]);
        assert_eq!(end[i], f.row_of(k), "cell {i} ends on its new row exactly");
        assert_eq!(later[i], f.row_of(k), "and stays there");
        assert_eq!(rgb(&start[i]), rgb(&f.row_of(pk)), "cell {i} starts on its old colours");
        assert_eq!(rgb(&before[i]), rgb(&f.row_of(pk)), "before t0 too");
        assert_eq!(start[i].wood[3], f.row_of(k).wood[3], "alphas are the new row's");
    }
    // Continuous: 100 steps across the fade, each moving at most its share of the way.
    const STEPS: usize = 100;
    let mut last = start.clone();
    for n in 1..=STEPS {
        let now = t0 + t.colour_fade_s * n as f32 / STEPS as f32;
        let here = at(now);
        for &i in &fading {
            let (a, b) = (rgb(&f.row_of(out.prev_keys[i])), rgb(&f.row_of(out.keys[i])));
            let (p, q) = (rgb(&last[i]), rgb(&here[i]));
            for c in 0..12 {
                let step = (q[c] - p[c]).abs();
                let share = (b[c] - a[c]).abs() / STEPS as f32;
                assert!(step <= share * 1.01 + 1e-5, "cell {i} channel {c} jumps {step} at {now}");
                let lo = a[c].min(b[c]) - 1e-5;
                let hi = a[c].max(b[c]) + 1e-5;
                assert!((lo..=hi).contains(&q[c]), "cell {i} channel {c} stays between its rows");
            }
        }
        last = here;
    }
}
