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
    // RF-OUTLINE: the crown edges over the claimed world come with the plant bytes.
    feed.record_plant_bytes(gpu, &mut encoder).unwrap();
    gpu.queue.submit([encoder.finish()]);
    let out = feed.read(gpu).unwrap();
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
    out
}

/// One settled stand moves within the same brick, repeatedly. Once each kernel has
/// seen those bindings and the uploads have retired, the same-sized edit reuses them.
#[test]
fn plant_expansion_reuses_a_warm_step_and_retires_its_dirty_pages_on_idle() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let shape = lib.push(&tree(0)[..1], 0, None).unwrap();
    let mut life = feed(&gpu, &lib, timing());
    let mut stand = record(shape, [1.0, 1.0], 0);
    stand.bits |= BIT_SETTLED;
    for (i, x) in [18, 19, 18, 19].into_iter().enumerate() {
        stand.anchor = pack_anchor(x, 2, 18);
        life.upsert(&[stand]);
        let mut encoder = gpu.encoder("moving stand");
        let start = gpu.creation_counts();
        life.advance_expansion(&gpu, &mut encoder, None).unwrap();
        if i >= 2 {
            assert_eq!(gpu.creation_counts(), start, "warm revision recording created resources");
        }
        assert_eq!(life.last_plant_update().geometry_slots, 1);
        let sent = gpu.queue.submit([encoder.finish()]);
        gpu.wait(Some(sent), std::time::Duration::from_secs(5)).unwrap();
    }
    let revision = life.out().revision;
    let mut encoder = gpu.encoder("settled stand");
    let start = gpu.creation_counts();
    let waits = gpu.waits();
    life.expire(100.0);
    life.advance_expansion(&gpu, &mut encoder, None).unwrap();
    assert_eq!(gpu.creation_counts(), start);
    assert_eq!(gpu.waits(), waits);
    assert_eq!(life.out().revision, revision);
    assert!(life.last_plant_update().dirty_pages.is_empty());
    assert!(life.last_plant_update().dirty_columns.is_empty());
    let live = life.read(&gpu).unwrap();
    assert_eq!(cells(&live, SLOT).keys().copied().collect::<Vec<_>>(), [(19, 2, 18)]);
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn plant_upload_sources_belong_to_the_encoder_that_recorded_them() {
    let Some(gpu) = open() else { return };
    let word = storage(&gpu, "plant upload target", 4, wgpu::BufferUsages::empty());
    let result = storage(&gpu, "plant upload observations", 8, wgpu::BufferUsages::empty());
    let write = |value: u32, at| {
        let mut enc = gpu.encoder("plant upload");
        let mut stage = Staging::default();
        stage.put(bytemuck::bytes_of(&value), &word);
        stage.record(&gpu, &mut enc).unwrap();
        enc.copy_buffer_to_buffer(&word, 0, &result, at, 4);
        enc.finish()
    };
    let a = write(17, 4);
    let b = write(29, 0);
    drop(write(71, 0));
    gpu.queue.submit([b, a]);
    assert_eq!(read_words(&gpu, &result, 8).unwrap(), [29, 17]);
    assert!(gpu.take_errors().is_empty());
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
        f.expire(t0 + t.window() - 0.01);
        assert_eq!(f.changing(), 1);
        f.expire(t0 + t.window());
        assert!(f.record(SLOT).alive(), "a settle keeps the stand");
        assert_eq!(f.changing(), 0);
        let after = cells(&expand(&gpu, &mut f), SLOT);
        assert_eq!(set(&after), now);
        assert!(after.values().all(|s| !s.leaving && s.time == SETTLED));
    }
}

/// A stand that leaves draws every cell it showed leaving (priority 2 in the bins); its slot
/// stays until the window has passed and then draws nothing (RF-SWITCH: the slot stays the
/// encoder's to remove and reuse).
#[test]
fn a_stand_that_leaves_fades_whole_and_draws_nothing_after_the_window() {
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
    f.expire(t0 + t.window() - 0.01);
    assert!(f.record(SLOT).alive(), "not yet");
    f.expire(t0 + t.window());
    assert!(!f.record(SLOT).alive(), "cleared after the window");
    let out = expand(&gpu, &mut f);
    assert!(cells(&out, SLOT).is_empty(), "a cleared slot draws nothing");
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

// --- checkpoint 3: fades that never jump, the emitter table, the emissive bit ---------------

/// Each drawn cell's index in an expansion, by its voxel.
fn index_of(out: &LifeRead, slot: u32) -> BTreeMap<(u32, u32, u32), usize> {
    let (a, b) = (out.offsets[slot as usize] as usize, out.offsets[slot as usize + 1] as usize);
    (a..b)
        .map(|i| {
            let (xyz, ..) = unpack_cell(out.cells[i]);
            ((xyz[0], xyz[1], xyz[2]), i)
        })
        .collect()
}

fn assert_close(a: [f32; 12], b: [f32; 12], what: &str) {
    for c in 0..12 {
        assert!((a[c] - b[c]).abs() <= 1e-5, "{what}: channel {c} {} against {}", a[c], b[c]);
    }
}

/// The colour on screen is continuous at a retarget: every cell shown before it and after
/// it (standing or now leaving) has the same colour at that moment, within float rounding.
/// A cell arriving after it has no colour state to go on from (one that was leaving grows
/// in again from nothing: the lifecycle's size, not its colour, checkpoint 2) and is not
/// compared.
/// Returns how many cells were compared and how many would have jumped had the new fade
/// started from the previous state's row.
fn continuous_at(
    f: &LifeFeed,
    before: (&LifeRead, &[VoxelStyle]),
    after: (&LifeRead, &[VoxelStyle]),
    what: &str,
) -> (usize, usize) {
    let (old, new) = (index_of(before.0, SLOT), index_of(after.0, SLOT));
    let (mut compared, mut would_jump) = (0, 0);
    for (xyz, &j) in &new {
        let Some(&i) = old.get(xyz) else { continue };
        let (_, _, _, leaving, time) = unpack_cell(after.0.cells[j]);
        if !leaving && time != SETTLED {
            continue;
        }
        assert_close(rgb(&before.1[i]), rgb(&after.1[j]), &format!("{what}, cell {xyz:?}"));
        compared += 1;
        // Without the capture the new fade would start from the row of the key it had.
        let naive = rgb(&f.row_of(before.0.keys[i]));
        if (0..12).any(|c| (naive[c] - rgb(&before.1[i])[c]).abs() > 0.01) {
            would_jump += 1;
        }
    }
    (compared, would_jump)
}

/// "Nothing pops": a colour change retargeted while its fade runs (at 30 %, 50 % and 90 %
/// of it) to a state that also thins a layer, then retargeted again half way through the
/// new fade. At each retarget every cell on screen before and after keeps its colour within
/// float rounding (cells that start to leave too), where starting from the previous row
/// would have jumped; each fade ends exactly on the newest row; expiry drops the captured
/// starts.
#[test]
fn a_retarget_mid_fade_starts_from_the_colour_on_screen() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let t = timing();
    let fade = t.colour_fade_s;
    let (sa, sb, sc) = (
        record(a, [1.0, 1.0], 0),
        record(a, [1.0, 1.0], 3),
        record(a, [0.6, 1.0], 1),
    );
    for share in [0.3f32, 0.5, 0.9] {
        let mut f = feed(&gpu, &lib, t);
        let mut all = BTreeSet::new();
        for s in [sc, sb, sa] {
            f.upsert(&[s]);
            all.extend(expand(&gpu, &mut f).keys);
        }
        f.colour_rows(&all.iter().map(|&k| (k, row(k))).collect::<Vec<_>>());
        let t0 = 100.0;
        f.upsert(&[changing(&sa, &sb, t0)]);
        let first = expand(&gpu, &mut f);
        let t1 = t0 + share * fade;
        let shown = f.resolve_colours(&gpu, t1).unwrap();
        // A fresh stand precedes the retarget in the batch. Using its clock for
        // the only capture would rewind the original stand to the start of its fade.
        let fresh = GpuInstance {
            slot: SLOT - 1,
            id: split_id(42),
            anchor: pack_anchor(45, 2, 30),
            t0,
            ..sa
        };
        f.upsert(&[fresh, changing(&sb, &sc, t1)]);
        let second = expand(&gpu, &mut f);
        assert!(!index_of(&second, fresh.slot).is_empty(), "the fresh stand draws too");
        assert_eq!(f.captured(), 1, "only the retarget captured its starts");
        assert!(second.cells.iter().any(|c| c[1] & 0x80000 != 0), "the thinned layer leaves");
        let start = f.resolve_colours(&gpu, t1).unwrap();
        let what = format!("retarget at {share}");
        let (n, jumps) = continuous_at(&f, (&first, &shown), (&second, &start), &what);
        assert!(n > 100 && jumps > 50, "{what}: {n} cells compared, {jumps} would have jumped");
        let end = f.resolve_colours(&gpu, t1 + fade).unwrap();
        for i in 0..second.keys.len() {
            assert_eq!(end[i], f.row_of(second.keys[i]), "{what}: cell {i} ends on its row");
        }
        // Again, half way through the new fade: back to the first state.
        let t2 = t1 + 0.5 * fade;
        let mid = f.resolve_colours(&gpu, t2).unwrap();
        f.upsert(&[changing(&sc, &sa, t2)]);
        let third = expand(&gpu, &mut f);
        let again = f.resolve_colours(&gpu, t2).unwrap();
        let what = format!("second retarget after {share}");
        let (n, jumps) = continuous_at(&f, (&second, &mid), (&third, &again), &what);
        assert!(n > 100 && jumps > 50, "{what}: {n} cells compared, {jumps} would have jumped");
        let end = f.resolve_colours(&gpu, t2 + fade).unwrap();
        for i in 0..third.keys.len() {
            assert_eq!(end[i], f.row_of(third.keys[i]), "{what}: cell {i} ends on its row");
        }
        f.expire(t2 + 10.0);
        expand(&gpu, &mut f);
        assert_eq!(f.captured(), 0, "expiry drops the captured starts");
    }
}

/// The table entry `world.wgsl`'s `cellEntry` finds for texture index `cell`.
fn entry(table: &[[u32; 4]], cap: u32, cell: u32) -> Option<[u32; 4]> {
    let key = cell + 1;
    let mut h = crate::voxel::emit_hash(key, cap) as usize;
    for _ in 0..crate::voxel::EMIT_PROBE {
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

/// CELL-SHRINK on the GPU: a fill change on one stand and a shape change on another. At two
/// moments of the change, `cellEntry` finds every arriving and leaving cell with its grow-in
/// size, and each live crown neighbour of the same key across x with the share of its edge
/// toward it (one less the size, the arriving neighbour's fading in); the host's entry is
/// there as `emit_table` packs it; a standing cell with no changing neighbour is not.
#[test]
fn every_arriving_and_leaving_cell_is_in_the_emitter_table() {
    use crate::voxel::{EMIT_PLANTS, EmitCell, edge_share_of, plant_size_of};
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let b = lib.push(&tree(2), 4, None).unwrap();
    let t = timing();
    let mut f = feed(&gpu, &lib, t);
    let (from, to) = (record(a, [1.0, 0.7], 0), record(a, [0.6, 1.0], 0));
    let other = |shape: u32| GpuInstance {
        slot: 9,
        anchor: pack_anchor(50, 3, 2),
        id: split_id(77),
        ..record(shape, [1.0, 1.0], 0)
    };
    f.upsert(&[from, other(a)]);
    expand(&gpu, &mut f);
    let t0 = 10.0;
    f.upsert(&[changing(&from, &to, t0), changing(&other(a), &other(b), t0)]);
    let out = expand(&gpu, &mut f);
    let (w, h) = (DIMS.0, DIMS.1);
    let host = (5 * h + 20) * w + 9;
    let host_cell = EmitCell::emitter(host, [0.2, 0.4, 0.6], 0.5);
    f.vine_fades(&[host_cell]);
    let part: BTreeMap<usize, u32> = out.bin_cells.iter().map(|e| (e[2] as usize, e[1] & 7)).collect();
    for clock in [t0 + 0.6, t0 + 1.3] {
        let mut encoder = gpu.encoder("emit table test");
        let e = f.record_emit_table(&gpu, &mut encoder, clock).unwrap();
        gpu.queue.submit([encoder.finish()]);
        let table = f.read_emit_table(&gpu, e.cap).unwrap();
        assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
        assert!(e.cap.is_power_of_two() && e.view & EMIT_PLANTS != 0 && e.view & 0xFFFFF == e.cap);
        let mut packed = Vec::new();
        crate::voxel::emit_table(&[host_cell], &mut packed);
        let want = packed.iter().find(|p| p[0] == host + 1).unwrap();
        assert_eq!(entry(&table, e.cap, host), Some(*want), "the host's entry");
        let (mut sized, mut edged) = (0, 0);
        for slot in [SLOT, 9] {
            let drawn = index_of(&out, slot);
            for (&(x, y, z), &i) in &drawn {
                let (_, _, _, leaving, time) = unpack_cell(out.cells[i]);
                if time == SETTLED {
                    continue;
                }
                let index = (z * h + y) * w + x;
                let got = entry(&table, e.cap, index).unwrap_or_else(|| panic!("cell {:?} is in the table", (x, y, z)));
                let size = crate::plants::cell_scale(clock, time, leaving, t.grow_s);
                if size < 1.0 {
                    assert!((plant_size_of(got[3]) - size).abs() <= 0.5 / 125.0 + 1e-4, "cell {:?} size", (x, y, z));
                    sized += 1;
                } else {
                    assert_eq!(plant_size_of(got[3]), 1.0);
                }
                if !matches!(part[&i], 2 | 3) {
                    continue;
                }
                let key = out.keys[i];
                for (nx, side) in [((x + w - 1) % w, 1usize), ((x + 1) % w, 0)] {
                    let Some(&n) = drawn.get(&(nx, y, z)) else { continue };
                    // RF-OUTLINE: a live neighbour of its key keeps its edge toward a changing
                    // cell open (a leaving one keeps its old edges), drawn at one less its size.
                    let n_leaving = out.cells[n][1] & 0x80000 != 0;
                    if n_leaving || out.keys[n] != key {
                        continue;
                    }
                    let open = (out.cells[n][3] >> 27) & if side == 1 { 2 } else { 1 };
                    assert_ne!(open, 0, "neighbour {nx} of {:?}: open toward it", (x, y, z));
                    let ne = entry(&table, e.cap, (z * h + y) * w + nx).expect("the neighbour is in the table");
                    let share = edge_share_of(ne[3], side);
                    assert!(
                        (share - (1.0 - size)).abs() <= 0.5 / 254.0 + 1e-4,
                        "neighbour {nx} of {:?}: edge {share} against {}",
                        (x, y, z),
                        1.0 - size
                    );
                    edged += 1;
                }
            }
        }
        assert!(sized > 20 && edged > 20, "{sized} sizes and {edged} edges checked at {clock}");
        // A standing cell with no changing neighbour is not looked up as one.
        let drawn = index_of(&out, SLOT);
        let lone = drawn.iter().find(|&(&(x, y, z), &i)| {
            let still = |c: [u32; 4]| f32::from_bits(c[2]) == SETTLED;
            still(out.cells[i])
                && [(x + w - 1) % w, (x + 1) % w]
                    .iter()
                    .all(|nx| drawn.get(&(*nx, y, z)).is_none_or(|&n| still(out.cells[n])))
        });
        let (&(x, y, z), _) = lone.expect("a settled cell away from the change");
        assert_eq!(entry(&table, e.cap, (z * h + y) * w + x), None);
    }
}

/// The emissive glyph bit in a binned crown cell's `r` follows its row's emission, and holds
/// while the cell fades out of an emitting row, until the change settles.
#[test]
fn the_emissive_bit_follows_the_row_and_holds_while_fading_out() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let t = timing();
    let mut f = feed(&gpu, &lib, t);
    let (lit, dark) = (record(a, [1.0, 1.0], 0), record(a, [1.0, 1.0], 2));
    let keys_of = |s: GpuInstance, f: &mut LifeFeed| {
        f.upsert(&[s]);
        expand(&gpu, f).keys.into_iter().collect::<BTreeSet<u32>>()
    };
    let dark_keys = keys_of(dark, &mut f);
    let lit_keys = keys_of(lit, &mut f);
    let mut rows: Vec<(u32, VoxelStyle)> = Vec::new();
    for &k in &lit_keys {
        let mut r = row(k);
        r.emit = [0.4, 0.2, 0.6, 0.0];
        rows.push((k, r));
    }
    for &k in dark_keys.difference(&lit_keys) {
        let mut r = row(k);
        r.emit = [0.0; 4];
        rows.push((k, r));
    }
    f.colour_rows(&rows);
    let bits = |f: &mut LifeFeed| {
        let mut encoder = gpu.encoder("emissive test");
        f.record_expand(&gpu, &mut encoder, None).unwrap();
        f.record_canopy(&gpu, &mut encoder, 0.0, None).unwrap();
        f.record_plant_bytes(&gpu, &mut encoder).unwrap();
        gpu.queue.submit([encoder.finish()]);
        let out = f.read(&gpu).unwrap();
        assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
        out.bin_cells
            .iter()
            .map(|e| (e[1] & 7, e[1] >> 5 & 1 == 1, out.keys[e[2] as usize]))
            .collect::<Vec<_>>()
    };
    let crowns = |v: &[(u32, bool, u32)], on: bool| {
        let c: Vec<_> = v.iter().filter(|e| matches!(e.0, 2 | 3)).collect();
        assert!(!c.is_empty());
        c.iter().all(|e| e.1 == on)
    };
    let now = bits(&mut f);
    assert!(crowns(&now, true), "an emitting row lights its crown cells");
    assert!(now.iter().filter(|e| e.0 == 1).all(|e| !e.1), "never a trunk");
    f.upsert(&[changing(&lit, &dark, 50.0)]);
    assert!(crowns(&bits(&mut f), true), "held while it fades out");
    f.expire(60.0);
    assert!(crowns(&bits(&mut f), false), "and gone once it has");
}

/// RF-SWITCH 3: **every life cell's bin entry names its row's role slot** (`w1` bits 16–23 =
/// `PLANT_ROLE_BASE` + the row's texture role, the wood alpha), which the compose writes as
/// the cell's `a`: what `cordCell` (the sun march, AO, the sky) and the mirror read. Roles
/// are given per key here, independently of the cell's part; a role past the last clamps.
#[test]
fn every_life_cell_names_its_rows_role_slot() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let mut f = feed(&gpu, &lib, timing());
    f.upsert(&[record(a, [1.0, 1.0], 0)]);
    let keys: BTreeSet<u32> = expand(&gpu, &mut f).keys.into_iter().collect();
    assert!(keys.len() > 1, "fixture: several keys");
    let role_of = |k: u32| k % 7;
    let rows: Vec<(u32, VoxelStyle)> = keys
        .iter()
        .map(|&k| {
            let mut r = row(k);
            r.wood[3] = role_of(k) as f32;
            (k, r)
        })
        .collect();
    f.colour_rows(&rows);
    let mut encoder = gpu.encoder("role slot test");
    f.record_expand(&gpu, &mut encoder, None).unwrap();
    f.record_canopy(&gpu, &mut encoder, 0.0, None).unwrap();
    f.record_plant_bytes(&gpu, &mut encoder).unwrap();
    gpu.queue.submit([encoder.finish()]);
    let out = f.read(&gpu).unwrap();
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
    assert!(!out.bin_cells.is_empty());
    for e in &out.bin_cells {
        let key = out.keys[e[2] as usize];
        let want = super::PLANT_ROLE_BASE + role_of(key).min(super::PLANT_ROLES - 1);
        assert_eq!((e[1] >> 16) & 0xFF, want, "cell of key {key}");
        assert!(want < 256);
    }
}

/// RF-SWITCH: **crown counts ignore crown cells inside solid terrain** (the CPU's
/// `count_crowns` never sees them). The tree's two 9x9 crowns stand at y 5 and 6; the terrain
/// lane makes y 5 solid in the columns x 16..=19 only. Against the same counts with no lane
/// bound, exactly those columns lose one crown cell, every other column keeps its count.
#[test]
fn crown_counts_ignore_crown_cells_inside_solid_terrain() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let (w, h, d) = DIMS;
    let counts = |lane: Option<&wgpu::Buffer>| {
        let mut f = feed(&gpu, &lib, timing());
        f.upsert(&[record(a, [1.0, 1.0], 0)]);
        let mut encoder = gpu.encoder("crown mask test");
        f.record_expand(&gpu, &mut encoder, None).unwrap();
        if let Some(lane) = lane {
            let mut solid = [0u32; 8];
            solid[0] = 1 << 1;
            f.record_glow_terrain(&gpu, &mut encoder, lane, solid).unwrap();
        }
        let canopy = f.record_canopy(&gpu, &mut encoder, 0.0, None).unwrap();
        f.record_plant_bytes(&gpu, &mut encoder).unwrap();
        gpu.queue.submit([encoder.finish()]);
        assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
        let cols = (w * d) as usize;
        read_words(&gpu, &canopy.buffer, 9 * cols as u64 * 4).unwrap()[8 * cols..].to_vec()
    };
    // Code 1 (solid) at y 5 under x 16..=19, code 0 (air) everywhere else.
    let mut codes = vec![0u8; (w * h * d).next_multiple_of(4) as usize];
    for z in 0..d {
        for x in 16..=19 {
            codes[((z * h + 5) * w + x) as usize] = 1;
        }
    }
    let lane = filled(&gpu, "crown mask lane", &codes, wgpu::BufferUsages::STORAGE).unwrap();
    let (open_counts, masked) = (counts(None), counts(Some(&lane)));
    let col = |x: u32, z: u32| (z * w + x) as usize;
    let (ax, az) = (ANCHOR.0, ANCHOR.2);
    assert_eq!(open_counts[col(ax, az)], 2, "fixture: two crown layers over the trunk");
    for z in 0..d {
        for x in 0..w {
            let lost = open_counts[col(x, z)] - masked[col(x, z)];
            let crowned = open_counts[col(x, z)] > 0;
            let want = u32::from(crowned && (16..=19).contains(&x));
            assert_eq!(lost, want, "column ({x}, {z})");
        }
    }
}

/// RF-SWITCH: **the host's mark emitters light the glow** with no instance at all (the
/// figures', carcasses' and vines' glow, `MarkGlow`'s sources): its own glow cell is lit in
/// its colour's hue, a cell past the reach is not, and replacing the list with nothing puts
/// the light out.
#[test]
fn mark_emitters_light_the_glow_without_instances() {
    let Some(gpu) = open() else { return };
    let lib = ShapeLib::new(keys());
    let mut f = feed(&gpu, &lib, timing());
    let (w, h, d) = DIMS;
    f.set_glow(GlowParams { gain: 1.0, reach: 2 });
    f.set_glow_terrain(&glow_terrain_counts(DIMS, |_, _, _| false));
    let g = (w.div_ceil(GLOW_CELL), h.div_ceil(GLOW_CELL), d.div_ceil(GLOW_CELL));
    let at = |x: u32, y: u32, z: u32| ((((z / GLOW_CELL) * g.1 + y / GLOW_CELL) * g.0 + x / GLOW_CELL) * 4) as usize;
    let glow = |f: &mut LifeFeed| {
        let mut encoder = gpu.encoder("mark glow test");
        f.record_glow(&gpu, &mut encoder, 1.0, &[1.0; 20]).unwrap();
        gpu.queue.submit([encoder.finish()]);
        assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
        f.read_glow(&gpu).unwrap()
    };
    f.mark_emitters(&[([20, 10, 30], [0.9, 0.1, 0.05])]);
    let lit = glow(&mut f);
    let own = &lit[at(20, 10, 30)..at(20, 10, 30) + 3];
    assert!(own[0] > 0 && own[0] > own[1] && own[0] > own[2], "the source's cell glows in its hue: {own:?}");
    let far = at((20 + 8 * GLOW_CELL) % w, 10, (30 + 8 * GLOW_CELL) % d);
    assert_eq!(&lit[far..far + 3], &[0, 0, 0], "past the reach: dark");
    assert!(h > 10);
    f.mark_emitters(&[]);
    let out = glow(&mut f);
    assert!(out.chunks(4).all(|c| c[..3] == [0, 0, 0]), "no source, no glow");
}

/// Each cell's size on screen at `t` (`plants::cell_scale`), 0 for a cell not drawn.
fn sizes_at(out: &LifeRead, slot: u32, t: f32, grow: f32) -> BTreeMap<(u32, u32, u32), f32> {
    cells(out, slot)
        .into_iter()
        .map(|(xyz, s)| (xyz, crate::plants::cell_scale(t, s.time, s.leaving, grow)))
        .collect()
}

/// "Nothing pops", sizes: a thinning makes a layer leave; at 30 %, 50 % and 90 % of those
/// cells' shrink the stand is retargeted back to full. Every cell's size is the same just
/// before and just after the retarget (within one of the emitter table's 125 size steps):
/// a cell part way out grows back from the size it had, not from nothing. Each then ends at
/// full size.
#[test]
fn a_cell_that_leaves_and_arrives_again_grows_from_the_size_it_had() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let t = timing();
    let step = 1.0 / 125.0;
    let (full, thin) = (record(a, [1.0, 1.0], 0), record(a, [0.4, 1.0], 0));
    for share in [0.3f32, 0.5, 0.9] {
        let mut f = feed(&gpu, &lib, t);
        f.upsert(&[full]);
        expand(&gpu, &mut f);
        let t0 = 40.0;
        f.upsert(&[changing(&full, &thin, t0)]);
        let first = expand(&gpu, &mut f);
        let leaving: Vec<f32> = cells(&first, SLOT).values().filter(|s| s.leaving).map(|s| s.time).collect();
        assert!(leaving.len() > 10, "the thinning drops cells");
        // No jitter and one height: every leaving cell starts its shrink together.
        let start = leaving[0];
        assert!(leaving.iter().all(|&m| m == start));
        let t1 = start + share * t.grow_s;
        let before = sizes_at(&first, SLOT, t1, t.grow_s);
        f.upsert(&[changing(&thin, &full, t1)]);
        let second = expand(&gpu, &mut f);
        let after = sizes_at(&second, SLOT, t1, t.grow_s);
        let mut mid = 0;
        for xyz in before.keys().chain(after.keys()) {
            let (b, a) = (before.get(xyz).copied().unwrap_or(0.0), after.get(xyz).copied().unwrap_or(0.0));
            assert!((b - a).abs() <= step, "share {share}: cell {xyz:?} jumps from {b} to {a}");
            if b > 1e-3 && b < 0.999 {
                mid += 1;
            }
        }
        assert!(mid > 10, "share {share}: {mid} cells were part way out");
        let end = sizes_at(&second, SLOT, t1 + t.fade_s, t.grow_s);
        assert_eq!(end.len(), before.len(), "share {share}: every cell of the full stand is back");
        for (xyz, s) in &end {
            assert!((s - 1.0).abs() < 1e-6, "share {share}: cell {xyz:?} ends at {s}, not full");
        }
        assert!(cells(&second, SLOT).values().all(|s| !s.leaving), "nothing leaves on the way back");
    }
}

/// The canopy shade of a stand that leaves eases out: the transmission at its disc's column
/// rises from the disc's own to clear without a step bigger than the ease allows, and the
/// column holds no shade once the leave is over.
#[test]
fn a_leaving_stands_shade_eases_out_and_is_gone_at_its_end() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let t = timing();
    let mut f = feed(&gpu, &lib, t);
    let (x, z, cell, tq) = (ANCHOR.0, ANCHOR.2, 12u16, 256u16);
    let mut r = record(a, [1.0, 1.0], 0);
    r.site = x | z << 16;
    r.discs[0] = pack_disc(cell, tq, 2, 4);
    f.upsert(&[r]);
    let shade = |f: &mut LifeFeed, clock: f32| -> f32 {
        let mut encoder = gpu.encoder("canopy ease test");
        f.record_expand(&gpu, &mut encoder, None).unwrap();
        f.record_canopy(&gpu, &mut encoder, clock, None).unwrap();
        gpu.queue.submit([encoder.finish()]);
        let bytes = f.read_canopy(&gpu).unwrap();
        assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
        let words: &[u32] = bytemuck::cast_slice(&bytes);
        let w = words[((z * 2) * DIMS.0 + x) as usize * 2];
        if w & 0xFFFF == 0 { 1.0 } else { (w >> 16) as f32 / 255.0 }
    };
    let own = f32::from(tq) / 1024.0;
    let t0 = 10.0;
    assert!((shade(&mut f, t0 - 1.0) - own).abs() <= 1.0 / 255.0, "a standing stand shades its column");
    f.leave(&[SLOT], t0);
    let n = 40;
    let mut last = shade(&mut f, t0);
    assert!((last - own).abs() <= 1.0 / 255.0, "the leave starts from the full shade");
    // The smoothstep's steepest slope is 1.5 a fade; a sample's step is 1/n of it.
    let most = (1.0 - own) * 1.5 / n as f32 + 2.0 / 255.0;
    for k in 1..=n {
        let now = shade(&mut f, t0 + t.fade_s * k as f32 / n as f32);
        assert!(now >= last - 1.0 / 255.0, "step {k}: the shade only lightens ({last} to {now})");
        assert!(now - last <= most, "step {k}: a jump from {last} to {now}");
        last = now;
    }
    assert_eq!(shade(&mut f, t0 + t.fade_s + 0.5), 1.0, "no shade once the leave is over");
}

/// What the plant pass reads per slot (`LifeFeed::record_draw`): each slot's tip is
/// `plants::tips_into`'s for its wind fields (within f32 rounding of the phases), its `t0`
/// and its candle curve's gain are its record's; a dead slot does not sway. The draw's
/// instance count is the expansion's total.
#[test]
fn the_slot_planes_carry_each_slots_tip_t0_and_gain() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let mut f = feed(&gpu, &lib, timing());
    let mut recs = Vec::new();
    for (i, &(x, amp, lag, curve)) in [(3.0f32, 1.5f32, 0.0f32, 0u32), (21.5, -0.8, 1.25, 3), (60.0, 2.0, 7.5, 17), (40.0, 0.0, 0.0, 2)].iter().enumerate() {
        let mut r = record(a, [1.0, 1.0], 0);
        r.slot = i as u32 * 3;
        r.id = split_id(0x1000 + i as u64);
        r.wind = [x, amp, lag];
        r.emit = curve;
        r.t0 = 5.0 + i as f32;
        recs.push(r);
    }
    f.upsert(&recs);
    let mut gains = [1.0f32; 20];
    for (i, g) in gains.iter_mut().enumerate() {
        *g = 0.25 + 0.05 * i as f32;
    }
    let breeze = crate::plants::Breeze::default();
    for seconds in [0.0f64, 3.7, 1234.56, 86_400.25] {
        let wind = LifeWind { breeze, seconds, rain: [0.0, 0.5, 0.25] };
        let mut encoder = gpu.encoder("slot planes test");
        f.record_expand(&gpu, &mut encoder, None).unwrap();
        let draw = f.record_draw(&gpu, &mut encoder, 9.0, &wind, &gains).unwrap();
        gpu.queue.submit([encoder.finish()]);
        let cap = draw.out.slot_cap as usize;
        let planes: Vec<f32> = bytemuck::cast_slice(&read_words(&gpu, &draw.slots, 16 * cap as u64).unwrap()).to_vec();
        let args = read_words(&gpu, &draw.args, 16).unwrap();
        let out = f.read(&gpu).unwrap();
        assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
        assert_eq!(args, vec![36, out.offsets[out.offsets.len() - 1], 0, 0], "every cell, 36 vertices each");
        let plants: Vec<crate::plants::PlantRec> =
            recs.iter().map(|r| crate::plants::PlantRec { x: r.wind[0], amp: r.wind[1], lag: r.wind[2] }).collect();
        let mut want = Vec::new();
        crate::plants::tips_into(&plants, &breeze, DIMS.0, seconds, wind.rain, &mut want);
        for (r, tip) in recs.iter().zip(want) {
            let s = r.slot as usize;
            assert!((planes[s] - tip).abs() <= 1e-3 * (1.0 + tip.abs()), "slot {s} at {seconds}: tip {} vs {tip}", planes[s]);
            assert_eq!(planes[cap + s], r.t0, "slot {s}: t0");
            assert_eq!(planes[2 * cap + s], gains[r.emit as usize], "slot {s}: its curve's gain");
            assert_eq!(planes[3 * cap + s].to_bits(), 0, "slot {s}: no captured starts");
        }
        assert_eq!(planes[1], 0.0, "an empty slot does not sway");
    }
}

/// PLANT-MV: with previous tips asked for, a draw's seventh plane is each slot's tip in the
/// previous draw's breeze (the first draw: its own), its `previous` that draw's clock and its
/// serial the next; without, the planes are six and the draw names no previous clock.
#[test]
fn the_seventh_plane_holds_each_slots_tip_in_the_last_draws_breeze() {
    let Some(gpu) = open() else { return };
    let mut lib = ShapeLib::new(keys());
    let a = lib.push(&tree(0), 4, None).unwrap();
    let mut f = feed(&gpu, &lib, timing());
    let mut recs = Vec::new();
    for (i, &(x, amp, lag)) in [(3.0f32, 1.5f32, 0.0f32), (21.5, -0.8, 1.25), (60.0, 2.0, 7.5)].iter().enumerate() {
        let mut r = record(a, [1.0, 1.0], 0);
        r.slot = i as u32 * 3;
        r.id = split_id(0x2000 + i as u64);
        r.wind = [x, amp, lag];
        recs.push(r);
    }
    f.upsert(&recs);
    let breeze = crate::plants::Breeze::default();
    let draw = |f: &mut LifeFeed, seconds: f64, clock: f32| {
        let wind = LifeWind { breeze, seconds, rain: [0.0, 0.5, 0.25] };
        let mut encoder = gpu.encoder("previous tips test");
        f.record_expand(&gpu, &mut encoder, None).unwrap();
        let d = f.record_draw(&gpu, &mut encoder, clock, &wind, &[1.0; 20]).unwrap();
        gpu.queue.submit([encoder.finish()]);
        let cap = d.out.slot_cap as u64;
        let planes: Vec<f32> = bytemuck::cast_slice(&read_words(&gpu, &d.slots, d.slots.size()).unwrap()).to_vec();
        assert_eq!(d.slots.size(), 4 * cap * if d.previous.is_some() { 7 } else { 6 });
        (d, planes)
    };
    let (off, _) = draw(&mut f, 1.0, 2.0);
    assert_eq!(off.previous, None, "no previous tips unless asked");
    f.set_previous_tips(true);
    let (first, p1) = draw(&mut f, 3.7, 4.0);
    // The draw before it (asked or not) is the previous breeze.
    assert_eq!(first.previous, Some(2.0));
    assert_eq!(first.serial, off.serial + 1);
    let (second, p2) = draw(&mut f, 3.95, 4.25);
    assert_eq!((second.previous, second.serial), (Some(4.0), first.serial + 1));
    let cap = second.out.slot_cap as usize;
    for r in &recs {
        let s = r.slot as usize;
        assert_eq!(p2[6 * cap + s].to_bits(), p1[s].to_bits(), "slot {s}: last draw's tip, bit for bit");
    }
    assert!(recs.iter().any(|r| p2[r.slot as usize] != p1[r.slot as usize]), "the breeze moved a tip");
    f.set_previous_tips(false);
    let (back, _) = draw(&mut f, 4.2, 4.5);
    assert_eq!(back.previous, None);
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
}

#[test]
fn a_pick_names_the_slot_only_on_a_life_plant_pixel() {
    let info = |kind: u32, slot: Option<u32>| 3 | 5 << 3 | kind << 11 | slot.map_or(0, |s| (s + 1) << PLANT_PICK_SHIFT);
    assert_eq!(plant_pick_slot([0, info(2, Some(0)), 0, 0]), Some(0));
    assert_eq!(plant_pick_slot([0, info(2, Some(149_386)), 0, 0]), Some(149_386));
    assert_eq!(plant_pick_slot([0, info(2, None), 0, 0]), None, "a stamped plant cell");
    assert_eq!(plant_pick_slot([0, info(1, None), 0, 0]), None, "terrain");
    assert_eq!(plant_pick_slot([0, info(3, None), 0, 0]), None, "an animal");
}


// Independent RF-LIFE tests: tiny authored shapes, explicit clocks and a seeded stream.
fn rf_life_random(seed: &mut u64) -> f32 {
    *seed = seed
        .wrapping_mul(2862933555777941757)
        .wrapping_add(3037000493);
    ((*seed >> 40) as f32 + 0.5) / (1u32 << 24) as f32
}

fn rf_life_fixture() -> (ShapeLib, u32, u32) {
    let mut lib = ShapeLib::new(keys());
    let trunk = ShapeCell {
        offset: [0, 0, 0],
        tag: 0,
        material: 1,
        rank: 0,
    };
    let crown = ShapeCell {
        offset: [0, 2, 0],
        tag: 0x10,
        material: 2,
        rank: 0,
    };
    let a = lib
        .push(
            &[
                trunk,
                crown,
                ShapeCell {
                    offset: [1, 2, 0],
                    tag: 0x10,
                    material: 2,
                    rank: 0,
                },
            ],
            2,
            None,
        )
        .unwrap();
    let b = lib
        .push(
            &[
                trunk,
                crown,
                ShapeCell {
                    offset: [-1, 2, 0],
                    tag: 0x10,
                    material: 2,
                    rank: 0,
                },
            ],
            2,
            None,
        )
        .unwrap();
    (lib, a, b)
}

fn rf_life_style(wilt: u32) -> VoxelStyle {
    let v = wilt as f32;
    VoxelStyle {
        wood: [0.1 + 0.17 * v, 0.8 - 0.13 * v, 0.05 + 0.11 * v, 0.0],
        crown: [0.2 + 0.1 * v, 0.7 - 0.12 * v, 0.1 + 0.09 * v, 0.0],
        heart: [0.05 + 0.2 * v, 0.6 - 0.1 * v, 0.3 + 0.05 * v, 0.0],
        emit: [0.03 * v, 0.02 * v, 0.01 * v, 0.0],
    }
}

fn rf_life_paint(f: &mut LifeFeed) {
    let k = keys();
    let mut rows = Vec::new();
    // ModelKey's documented radices; species 4 is the authored record's species.
    for class in 0..5 {
        for material in 1..=2 {
            for band in 0..k.bands {
                for wilt in 0..k.wilt_levels {
                    let key = (((4 * 5 + class) * k.materials + material) * k.bands + band)
                        * k.wilt_levels
                        + wilt;
                    rows.push(((key * 4 + 1) * 3 * 2, rf_life_style(wilt)));
                }
            }
        }
    }
    f.colour_rows(&rows);
}

#[test]
fn rf_life_nested_colour_retargets() {
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing nested colour reference");
    let (mut lib, _, _) = rf_life_fixture();
    let a = lib
        .push(
            &[
                ShapeCell {
                    offset: [0, 1, 0],
                    tag: 0x10,
                    material: 2,
                    rank: 0,
                },
                ShapeCell {
                    offset: [1, 2, 0],
                    tag: 0x10,
                    material: 2,
                    rank: 0,
                },
                ShapeCell {
                    offset: [0, 2, 1],
                    tag: 0x10,
                    material: 2,
                    rank: 0,
                },
            ],
            2,
            None,
        )
        .unwrap();
    let t = LifeTiming {
        fade_s: 3.0,
        grow_s: 0.6,
        jitter: 0.0,
        colour_fade_s: 2.0,
    };
    let mut f = feed(&gpu, &lib, t);
    rf_life_paint(&mut f);
    let mut current = record(a, [1.0, 1.0], 0);
    f.upsert(&[current]);
    expand(&gpu, &mut f);
    let mut start = rgb(&rf_life_style(0));
    let mut target = start;
    let mut t0 = 10.0;
    let mut seed = 0x18fc_d743_2b90_6165;
    for step in 0..14 {
        let share = 0.1 + 0.8 * rf_life_random(&mut seed);
        let now = t0 + t.colour_fade_s * share;
        let expected =
            std::array::from_fn::<_, 12, _>(|c| start[c] + (target[c] - start[c]) * share);
        let before = f.resolve_colours(&gpu, now).unwrap();
        assert_eq!(before.len(), 3);
        for row in &before {
            for c in 0..12 {
                assert!(
                    (rgb(row)[c] - expected[c]).abs() < 2e-5,
                    "linear CPU fade at step {step}, channel {c}: actual {:?}, expected {expected:?}",
                    rgb(row)
                );
            }
        }
        let wilt = ((current.look & 15) + 1 + (rf_life_random(&mut seed) * 3.0) as u32) % 5;
        let next = record(a, [1.0, 1.0], wilt as u8);
        f.upsert(&[changing(&current, &next, now)]);
        expand(&gpu, &mut f);
        let after = f.resolve_colours(&gpu, now).unwrap();
        for (old, new) in before.iter().zip(&after) {
            for c in 0..12 {
                assert!(
                    (rgb(old)[c] - rgb(new)[c]).abs() < 2e-5,
                    "colour/emit pop at step {step}, channel {c}"
                );
            }
        }
        start = expected;
        target = rgb(&rf_life_style(wilt));
        t0 = now;
        current = next;
    }
    for row in f
        .resolve_colours(&gpu, t0 + t.colour_fade_s + 0.25)
        .unwrap()
    {
        assert_eq!(rgb(&row), target, "ends exactly on the latest authored row");
    }
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn rf_life_random_fill_reversals_keep_size_and_emit_entries() {
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing size reversals and emitter lookup");
    let (lib, a, _b) = rf_life_fixture();
    let t = LifeTiming {
        fade_s: 0.75,
        grow_s: 0.75,
        jitter: 0.0,
        colour_fade_s: 1.5,
    };
    let mut f = feed(&gpu, &lib, t);
    let mut current = record(a, [1.0, 1.0], 0);
    f.upsert(&[current]);
    let mut out = expand(&gpu, &mut f);
    let mut seed = 0xb803_d35e_a904_57ab;
    let mut now = 30.0;
    let mut previous_full = true;
    let (mut changes, mut partial, mut arrivals, mut departures) = (0, 0, 0, 0);
    for step in 0..16 {
        now += 0.05 + 0.3 * rf_life_random(&mut seed);
        let before = sizes_at(&out, SLOT, now, t.grow_s);
        partial += before.values().filter(|&&s| s > 0.0 && s < 1.0).count();
        // Reversible fill toggles exercise both arrival -> leave and leave -> arrival.
        // Cells absent again on a retarget have their own ignored test below.
        let full = !previous_full;
        let shape = current.shape;
        let next = record(shape, [if full { 1.0 } else { 0.0 }, 1.0], 0);
        f.upsert(&[changing(&current, &next, now)]);
        out = expand(&gpu, &mut f);
        let after = sizes_at(&out, SLOT, now, t.grow_s);
        for (&xyz, &size) in &before {
            assert!(
                (size - after.get(&xyz).copied().unwrap_or(0.0)).abs() <= 1.0 / 125.0,
                "size pop at step {step}, {xyz:?}: {size} -> {:?}",
                after.get(&xyz)
            );
        }
        let mut enc = gpu.encoder("independent emitter reference");
        let table = f.record_emit_table(&gpu, &mut enc, now).unwrap();
        gpu.queue.submit([enc.finish()]);
        let entries = f.read_emit_table(&gpu, table.cap).unwrap();
        for (&xyz, s) in &cells(&out, SLOT) {
            if s.time == SETTLED {
                continue;
            }
            changes += 1;
            if s.leaving {
                departures += 1;
            } else {
                arrivals += 1;
            }
            let packed = (xyz.2 * DIMS.1 + xyz.1) * DIMS.0 + xyz.0;
            // A cell drawn whole needs no entry (`cellEntry` finds none: whole). RF-OUTLINE: a
            // whole leaving cell beside its own leaving neighbour no longer gets one as that
            // neighbour's edge (a leaving cell keeps its old edges, closed toward it).
            let Some(entry) = entry(&entries, table.cap, packed) else {
                assert!(after[&xyz] >= 1.0 - 1.0 / 125.0, "missing emitter at {xyz:?}");
                continue;
            };
            // emit_table's low seven bits: 0 means full, otherwise 1+round(125*s).
            let decoded = crate::voxel::plant_size_of(entry[3]);
            assert!(
                (decoded - after[&xyz]).abs() <= 1.0 / 125.0,
                "emitter size at {xyz:?}"
            );
        }
        current = next;
        previous_full = full;
    }
    assert!(
        changes > 10 && partial > 10 && arrivals > 0 && departures > 0,
        "non-vacuous partial-size reversals and table lookup"
    );
    let end = now + t.window() + 0.01;
    f.expire(end);
    out = expand(&gpu, &mut f);
    let expected = if previous_full { 3 } else { 1 };
    assert_eq!(out.cells.len(), expected);
    assert!(
        sizes_at(&out, SLOT, end, t.grow_s)
            .values()
            .all(|&s| s == 1.0)
    );
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn rf_life_removed_slots_wait_for_fade() {
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing removal/re-add lifecycle");
    let (lib, a, _) = rf_life_fixture();
    let t = LifeTiming {
        fade_s: 2.0,
        grow_s: 0.7,
        jitter: 0.0,
        colour_fade_s: 3.5,
    };
    let mut f = feed(&gpu, &lib, t);
    let mut seed = 0xa0e6_42f7_5c03_d8a1;
    for episode in 0..6 {
        let settled = record(a, [1.0, 1.0], 0);
        let t0 = 10.0 + episode as f32 * 10.0;
        f.upsert(&[settled]);
        expand(&gpu, &mut f);
        f.leave(&[SLOT], t0);
        let out = expand(&gpu, &mut f);
        assert_eq!(out.cells.len(), 3);
        assert!(
            cells(&out, SLOT)
                .values()
                .all(|s| s.leaving && s.priority == 2 && s.bin_leaving)
        );
        let now = t0 + t.window() * rf_life_random(&mut seed);
        // Mid-leave: still drawn (the encoder owns the slot; expiry never frees it).
        f.expire(now);
        assert!(f.record(SLOT).alive(), "slot drawn mid-leave");
        let leave_at = now + 5.0;
        f.leave(&[SLOT], leave_at);
        expand(&gpu, &mut f);
        f.expire(leave_at + t.window() - 0.01);
        assert!(
            f.record(SLOT).alive(),
            "slot retained through complete window"
        );
        f.expire(leave_at + t.window() + 0.01);
        let empty = expand(&gpu, &mut f);
        assert!(empty.cells.is_empty() && empty.bin_cells.is_empty());
        assert!(!f.record(SLOT).alive());
    }
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn rf_life_absent_ghost_survives_retarget() {
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing known absent-ghost regression");
    let (lib, a, _) = rf_life_fixture();
    let t = LifeTiming {
        fade_s: 2.0,
        grow_s: 1.0,
        jitter: 0.0,
        colour_fade_s: 2.0,
    };
    let mut f = feed(&gpu, &lib, t);
    let full = record(a, [1.0, 1.0], 0);
    let bare = record(a, [0.0, 1.0], 0);
    f.upsert(&[full]);
    expand(&gpu, &mut f);
    f.upsert(&[changing(&full, &bare, 10.0)]);
    let before = expand(&gpu, &mut f);
    let shown = sizes_at(&before, SLOT, 11.4, t.grow_s);
    let recoloured = record(a, [0.0, 1.0], 3);
    f.upsert(&[changing(&bare, &recoloured, 11.4)]);
    let after = expand(&gpu, &mut f);
    let now = sizes_at(&after, SLOT, 11.4, t.grow_s);
    assert!(shown.values().any(|&s| s > 0.0 && s < 1.0));
    for (xyz, size) in shown {
        assert!(
            (size - now.get(&xyz).copied().unwrap_or(0.0)).abs() <= 1.0 / 125.0,
            "still-visible leaving cell {xyz:?} popped from {size} to {:?}",
            now.get(&xyz)
        );
    }
}

#[test]
fn rf_life_canopy_dirty_is_changed_columns() {
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing exact canopy dirty-brick reference");
    let (lib, a, _) = rf_life_fixture();
    let mut f = feed(&gpu, &lib, timing());
    let mut r = record(a, [1.0, 1.0], 0);
    r.site = 0;
    r.discs[0] = pack_disc(12, 512, 2, 4);
    let (bw, bh, bd) = (DIMS.0.div_ceil(8), DIMS.1.div_ceil(8), DIMS.2.div_ceil(8));
    let words = (bw * bh * bd).div_ceil(32);
    let dirty = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("independent canopy dirty"),
        size: u64::from(words) * 4,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut expected_old = BTreeSet::new();
    for (step, (x, z)) in [(0u32, 0u32), (17, 19), (17, 19)].into_iter().enumerate() {
        r.site = x | z << 16;
        f.upsert(&[r]);
        let mut enc = gpu.encoder("independent canopy dirty");
        f.record_expand(&gpu, &mut enc, None).unwrap();
        enc.clear_buffer(&dirty, 0, None);
        f.record_canopy(&gpu, &mut enc, 0.0, Some(&dirty)).unwrap();
        gpu.queue.submit([enc.finish()]);
        let mut columns = BTreeSet::new();
        for dx in -2i32..=2 {
            for dz in -2i32..=2 {
                if dx * dx + dz * dz <= 4 {
                    columns.insert((
                        (x as i32 + dx).rem_euclid(DIMS.0 as i32) as u32,
                        (z as i32 + dz).rem_euclid(DIMS.2 as i32) as u32,
                    ));
                }
            }
        }
        let moved: BTreeSet<_> = expected_old
            .symmetric_difference(&columns)
            .copied()
            .collect();
        let mut expected = vec![0u32; words as usize];
        for (cx, cz) in moved {
            for by in 0..bh {
                let b = cx / 8 + bw * (by + bh * (cz / 8));
                expected[b as usize / 32] |= 1 << (b % 32);
            }
        }
        assert_eq!(
            read_words(&gpu, &dirty, u64::from(words) * 4).unwrap(),
            expected,
            "only changed canopy columns, step {step}"
        );
        expected_old = columns;
    }
    assert!(gpu.take_errors().is_empty());
}

// A whole stand re-added mid-leave grows back from the size it shrank to, as a per-cell fill
// reversal does (`BIT_RETURN`).
#[test]
fn rf_life_removed_readd_keeps_size() {
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing whole-stand re-add continuity");
    let (lib, a, _) = rf_life_fixture();
    let t = LifeTiming {
        fade_s: 2.0,
        grow_s: 0.7,
        jitter: 0.0,
        colour_fade_s: 3.5,
    };
    let mut f = feed(&gpu, &lib, t);
    let full = record(a, [1.0, 1.0], 0);
    f.upsert(&[full]);
    expand(&gpu, &mut f);
    f.leave(&[SLOT], 10.0);
    let old = expand(&gpu, &mut f);
    let clock = 10.0 + (t.fade_s - t.grow_s) + t.grow_s * 0.5;
    let before = sizes_at(&old, SLOT, clock, t.grow_s);
    assert!(
        before.values().all(|&s| s > 0.4 && s < 0.6),
        "all cells visibly half shrunk"
    );
    f.expire(clock);
    assert!(f.record(SLOT).alive(), "slot drawn mid-leave");
    f.upsert(&[changing(&full, &full, clock)]);
    let new = expand(&gpu, &mut f);
    let after = sizes_at(&new, SLOT, clock, t.grow_s);
    for (xyz, size) in before {
        assert!(
            (size - after.get(&xyz).copied().unwrap_or(0.0)).abs() <= 1.0 / 125.0,
            "whole-stand re-add popped {xyz:?} from {size} to {:?}",
            after.get(&xyz)
        );
    }
}

#[test]
fn rf_life_shape_reversals_preserve_visible_cells() {
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing nested shape reversals");
    let (lib, a, b) = rf_life_fixture();
    let t = LifeTiming {
        fade_s: 0.9,
        grow_s: 0.9,
        jitter: 0.0,
        colour_fade_s: 1.2,
    };
    let mut f = feed(&gpu, &lib, t);
    let mut current = record(a, [1.0, 1.0], 0);
    f.upsert(&[current]);
    let mut out = expand(&gpu, &mut f);
    let mut clock = 70.0;
    let mut seed = 0x93e5_40b8_a967_0c21;
    let mut checked_partial = 0;
    for _ in 0..12 {
        clock += 0.1 + 0.3 * rf_life_random(&mut seed);
        let before = sizes_at(&out, SLOT, clock, t.grow_s);
        checked_partial += before.values().filter(|&&s| s > 0.0 && s < 1.0).count();
        let next = record(if current.shape == a { b } else { a }, [1.0, 1.0], 0);
        f.upsert(&[changing(&current, &next, clock)]);
        out = expand(&gpu, &mut f);
        let after = sizes_at(&out, SLOT, clock, t.grow_s);
        for (&xyz, &size) in &before {
            assert!(
                (size - after.get(&xyz).copied().unwrap_or(0.0)).abs() <= 1.0 / 125.0,
                "shape reversal popped {xyz:?}: {size} -> {:?}",
                after.get(&xyz)
            );
        }
        for (&xyz, &size) in &after {
            if !before.contains_key(&xyz) {
                assert!(size <= 1.0 / 125.0, "new cell starts from zero");
            }
        }
        current = next;
    }
    assert!(
        checked_partial > 10,
        "nested shape fades were visibly running"
    );
    let end = clock + t.window() + 0.01;
    f.expire(end);
    assert!(f.record(SLOT).alive(), "live slot retained");
    out = expand(&gpu, &mut f);
    // Twelve A/B reversals end on A: the anchor, crown above it and crown one cell
    // along negative world x (the record has quarter turn two).
    let expected = BTreeSet::from([
        (ANCHOR.0, ANCHOR.1, ANCHOR.2),
        (ANCHOR.0, ANCHOR.1 + 2, ANCHOR.2),
        (ANCHOR.0 - 1, ANCHOR.1 + 2, ANCHOR.2),
    ]);
    assert_eq!(set(&cells(&out, SLOT)), expected);
    assert!(
        sizes_at(&out, SLOT, end, t.grow_s)
            .values()
            .all(|&s| s == 1.0)
    );
    assert!(gpu.take_errors().is_empty());
}
