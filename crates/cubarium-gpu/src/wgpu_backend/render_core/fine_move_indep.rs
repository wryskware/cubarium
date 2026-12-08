//! MOVE-TESTS (independent): the fine pass's kept cover rows and its partial entry upload,
//! against their documented laws. No device.
//!
//! - **Upload**: whatever lists follow one another (an entry changed at the start or the end,
//!   the list shrinking, growing past any length it had, entries trading places, nothing held),
//!   writing [`changed_span`] of each new list over what the device held leaves the device
//!   holding the new list, byte for byte, as a whole upload would.
//! - **Kept rows**: a [`MeadowGrid`] brought up to date by [`MeadowGrid::refresh`] from the
//!   instances and models named dirty holds what a grid made whole from the same lists holds
//!   (each instance's row, whether it is a cover brick, which bricks share a tile and each tile's
//!   box), and makes the rows of exactly what it was told changed.
//!
//! Both are bounded sequences from a fixed LCG; the seed and the step are in every message.
#![forbid(unsafe_code)]

use super::{EntryGpu,FineInstance, FinePlace, GridDirty, MeadowGrid, Model, changed_span};
use crate::fine::{Colour, Fill, Grid, ModelSpec};

/// A small fixed LCG: `next(n)` in `0..n`.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n.max(1)
    }
}

fn bytes(list: &[EntryGpu]) -> &[u8] {
    bytemuck::cast_slice(list)
}

/// An entry told apart by `tag` (a distinct value in every field the shader reads).
fn tagged(tag: u32) -> EntryGpu {
    let t = tag as f32;
    EntryGpu { pos: [t, t + 0.5, -t, 1.0], sway: [t, 0.0, -2.0, 0.0], k: [-1, tag as i32, 0, 0], ..EntryGpu::default() }
}

/// **Writing the changed span over what the device held leaves the device holding the new
/// list, whatever followed what.** The device is a buffer of fixed room that starts full of
/// garbage; each frame's list is made from the last by one of: the first entry changed, the
/// last changed, a middle one changed, two entries trading places, the list cut shorter, grown
/// past every length it had, emptied, made anew, left the same; and now and then the pass
/// holds nothing (its last frame uploaded nothing: everything goes up). After each write the
/// device's first `len` entries must be the new list's bytes, and the span must lie inside the
/// list. Rejects a span that stops at the old length on a longer list, misses an entry moved
/// at either end, or trusts a held list longer than the new one.
#[test]
fn the_device_after_each_span_write_holds_the_new_list_as_a_whole_upload_would() {
    const SEED: u64 = 0x00C0_FFEE_5EED;
    const ROOM: usize = 96;
    let mut rng = Lcg(SEED);
    let garbage = EntryGpu { pos: [f32::NAN, -9e9, 9e9, -1.0], k: [i32::MIN; 4], ..EntryGpu::default() };
    let mut device = vec![garbage; ROOM];
    let mut held: Option<Vec<EntryGpu>> = None;
    let mut list: Vec<EntryGpu> = (0..12).map(tagged).collect();
    let mut fresh_tag = 1000u32;
    let mut longest = list.len();
    let mut kinds = [0usize; 10];
    for step in 0..600 {
        let kind = rng.next(10) as usize;
        kinds[kind] += 1;
        let mut tag = || {
            fresh_tag += 1;
            tagged(fresh_tag)
        };
        match kind {
            0 if !list.is_empty() => list[0] = tag(),
            1 if !list.is_empty() => {
                let n = list.len();
                list[n - 1] = tag();
            }
            2 if list.len() > 2 => {
                let i = 1 + rng.next(list.len() as u64 - 2) as usize;
                list[i] = tag();
            }
            3 if list.len() > 1 => {
                let (a, b) = (rng.next(list.len() as u64) as usize, rng.next(list.len() as u64) as usize);
                list.swap(a, b);
            }
            4 if !list.is_empty() => {
                let keep = rng.next(list.len() as u64) as usize;
                list.truncate(keep);
            }
            5 => {
                // Past the longest list so far (bounded by the room).
                let to = (longest + 1 + rng.next(8) as usize).min(ROOM);
                while list.len() < to {
                    list.push(tag());
                }
            }
            6 => list.clear(),
            7 => {
                let n = 1 + rng.next(ROOM as u64) as usize;
                list = (0..n).map(|_| tag()).collect();
            }
            8 => {}
            _ => {
                // The pass's last frame uploaded nothing (no entries and no bones): nothing held.
                held = None;
            }
        }
        longest = longest.max(list.len());
        let was = held.as_deref().unwrap_or(&[]);
        let (from, to) = changed_span(&list, was);
        assert!(from <= to && to <= list.len(), "seed {SEED:#x} step {step} (kind {kind}): span {from}..{to} of {}", list.len());
        device[from..to].copy_from_slice(&list[from..to]);
        assert!(
            bytes(&device[..list.len()]) == bytes(&list),
            "seed {SEED:#x} step {step} (kind {kind}): the device differs from the new list after writing {from}..{to} \
             (new {} entries, held {:?})",
            list.len(),
            held.as_ref().map(Vec::len)
        );
        held = Some(list.clone());
    }
    assert!(kinds.iter().all(|&k| k > 20), "every kind of change was tried: {kinds:?}");
}

/// A model of `cells` cells laid along x (a different radius and centre for each count),
/// `levels` levels, finest `finest`.
fn model(cells: i32, finest: f32, levels: usize) -> Model {
    Model::build(
        &ModelSpec { name: "move-indep".into(), finest, anchor: [0.0; 3], levels, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..cells).map(|i| ([i, i % 2, 0], 0u16, 0u8))),
        vec![Colour { base: [0.3, 0.6, 0.3], emit: None }],
    )
    .unwrap()
}

fn grid_whole(list: &[FineInstance], models: &[Model], wd: (f32, f32), tile: f32) -> MeadowGrid {
    let mut g = MeadowGrid::default();
    g.refresh(list, models, wd, tile, &mut GridDirty { all: true, ..GridDirty::default() });
    g
}

/// The grid's meaning, independent of how its tiles are numbered: each instance's row and
/// whether it is a brick, which bricks share a tile, and the box of each brick's tile.
fn same_grid(kept: &MeadowGrid, whole: &MeadowGrid, what: &str) {
    assert_eq!(kept.of.len(), whole.of.len(), "{what}: instances");
    assert_eq!(kept.rows, whole.rows, "{what}: rows");
    let n = whole.of.len();
    for i in 0..n {
        let (k, w) = (kept.of[i], whole.of[i]);
        assert_eq!(k == MeadowGrid::NONE, w == MeadowGrid::NONE, "{what}: instance {i} is a brick in one grid only");
        if w == MeadowGrid::NONE {
            continue;
        }
        assert_eq!(kept.boxes[k as usize], whole.boxes[w as usize], "{what}: instance {i}'s tile box");
        for j in i + 1..n {
            if whole.of[j] != MeadowGrid::NONE {
                assert_eq!(kept.of[j] == k, whole.of[j] == w, "{what}: instances {i} and {j} share a tile in one grid only");
            }
        }
    }
}

/// **A grid kept row by row through a long run of edits is the grid made whole**, and makes
/// exactly the rows it was told changed. 50 instances in a 64 x 32 world, tiles of 16; each
/// step makes one to four edits before one refresh: a brick moved (to another tile, out of
/// the world either side, back in), a brick turned unlayered or layered again, a brick moved to
/// another model (one not in the list yet, too), an instance turned free, a model put in place
/// (another size, so its bricks' rows and boxes change) or added at the end (bricks already
/// naming it become bricks). Now and then the list's length or the tile size changes with
/// nothing else said: the refresh must notice that by itself and make the grid whole. Rejects
/// a box left holding a brick that moved away, a tile id reused for two tiles, a stale row
/// after a model put or for a brick that left the world, and a refresh that skips a length
/// change.
#[test]
fn a_grid_kept_through_a_long_run_of_edits_is_the_grid_made_whole() {
    const SEED: u64 = 0x6A1D_0BEE;
    let wd = (64.0, 32.0);
    let mut rng = Lcg(SEED);
    let mut models = vec![model(3, 1.0, 2), model(6, 0.5, 2), model(1, 0.25, 1)];
    let place = |rng: &mut Lcg, layered: bool| {
        // x and z a little past the world either side: some bricks stand outside it.
        let x = rng.next(80 * 4) as f32 / 4.0 - 8.0;
        let z = rng.next(48 * 4) as f32 / 4.0 - 8.0;
        FinePlace::Meadow { pos: [x, 2.0 + rng.next(4) as f32, z], layered, still: rng.next(2) == 1 }
    };
    let mut list: Vec<FineInstance> =
        (0..50).map(|i| FineInstance { key: i, model: (i % 3) as usize, place: place(&mut rng, true) }).collect();
    let mut tile = 16.0;
    let mut kept = grid_whole(&list, &models, wd, tile);
    let (mut partial, mut whole_steps) = (0, 0);
    for step in 0..400 {
        let what = format!("seed {SEED:#x} step {step}");
        let mut dirty = GridDirty::default();
        let mut touched: Vec<usize> = Vec::new();
        let mut put: Vec<usize> = Vec::new();
        let (len_before, tile_before) = (list.len(), tile);
        for _ in 0..1 + rng.next(4) {
            let i = rng.next(list.len() as u64) as usize;
            match rng.next(16) {
                0..=6 => {
                    let layered = !matches!(list[i].place, FinePlace::Meadow { layered: false, .. });
                    list[i].place = place(&mut rng, layered);
                    touched.push(i);
                }
                7 | 8 => {
                    if let FinePlace::Meadow { pos, layered, still } = list[i].place {
                        list[i].place = FinePlace::Meadow { pos, layered: !layered, still };
                    } else {
                        list[i].place = place(&mut rng, true);
                    }
                    touched.push(i);
                }
                9 | 10 => {
                    // Possibly a model not in the list yet.
                    list[i].model = rng.next(models.len() as u64 + 1) as usize;
                    touched.push(i);
                }
                11 => {
                    list[i].place = FinePlace::Free { pos: [5.0, 2.0, 5.0], heading: 0.0 };
                    touched.push(i);
                }
                12 | 13 => {
                    let m = rng.next(models.len() as u64 + 1) as usize;
                    let new = model(1 + rng.next(9) as i32, [1.0, 0.5, 0.25][rng.next(3) as usize], 1 + rng.next(2) as usize);
                    if m == models.len() {
                        models.push(new);
                    } else {
                        models[m] = new;
                    }
                    put.push(m);
                }
                14 => {
                    // A list of another length, nothing said: the refresh sees it itself.
                    if rng.next(2) == 0 && list.len() > 10 {
                        list.pop();
                    } else {
                        let key = 1000 + step as u64;
                        list.push(FineInstance { key, model: rng.next(models.len() as u64) as usize, place: place(&mut rng, true) });
                    }
                }
                _ => {
                    // Another tile size, nothing said.
                    tile = [16.0, 8.0, 12.0][rng.next(3) as usize];
                }
            }
        }
        // A step whose edits end with another length or tile (a push and a pop cancel).
        let whole = list.len() != len_before || tile != tile_before;
        dirty.instances = touched.clone();
        dirty.models = put.clone();
        let before = kept.made;
        kept.refresh(&list, &models, wd, tile, &mut dirty);
        let made = kept.made - before;
        same_grid(&kept, &grid_whole(&list, &models, wd, tile), &what);
        if whole {
            whole_steps += 1;
            assert_eq!(made, list.len() as u64, "{what}: a new length or tile makes every row");
        } else {
            partial += 1;
            // Exactly the instances named and those standing on a model put.
            let mut want: Vec<usize> = touched.iter().copied().filter(|&n| n < list.len()).collect();
            want.extend((0..list.len()).filter(|&n| put.contains(&list[n].model)));
            want.sort_unstable();
            want.dedup();
            assert_eq!(made, want.len() as u64, "{what}: rows made");
        }
        // Nothing changed: nothing made, the grid the same.
        let before = kept.made;
        kept.refresh(&list, &models, wd, tile, &mut GridDirty::default());
        assert_eq!(kept.made, before, "{what}: a refresh with nothing changed makes nothing");
    }
    assert!(partial > 200 && whole_steps > 20, "both kinds of refresh were tried ({partial} kept, {whole_steps} whole)");
}

/// **A refresh empties what it was told, made whole or not, so the next refresh with nothing
/// changed makes no row.** The pass keeps one `GridDirty` between frames: a brick moved (its
/// index named) and then the models set again (everything) before one frame, the frame after
/// that, under a still scene and a moving camera, must make no rows (`refresh`'s own doc:
/// "`dirty` is emptied"). Rejects a whole refresh that leaves the named instances behind, to be
/// made again on every later frame until something else changes.
#[test]
fn a_refresh_made_whole_forgets_the_instances_named_before_it() {
    let models = vec![model(3, 1.0, 2), model(5, 0.5, 2)];
    let wd = (64.0, 32.0);
    let mut list: Vec<FineInstance> = (0..20)
        .map(|i| FineInstance { key: i, model: (i % 2) as usize,
            place: FinePlace::Meadow { pos: [(i * 3) as f32, 2.0, (i % 5 * 6) as f32], layered: true, still: false } })
        .collect();
    // The pass's own book, kept between frames.
    let mut dirty = GridDirty { all: true, ..GridDirty::default() };
    let mut grid = MeadowGrid::default();
    grid.refresh(&list, &models, wd, 16.0, &mut dirty);
    // Between two frames: brick 4 moved (named), then the models set again (everything).
    list[4].place = FinePlace::Meadow { pos: [40.0, 2.0, 20.0], layered: true, still: false };
    dirty.instances.push(4);
    dirty.all = true;
    let before = grid.made;
    grid.refresh(&list, &models, wd, 16.0, &mut dirty);
    assert_eq!(grid.made - before, list.len() as u64, "made whole");
    same_grid(&grid, &grid_whole(&list, &models, wd, 16.0), "after the whole refresh");
    // The next frames: nothing changed.
    for frame in 0..2 {
        let (before, named) = (grid.made, dirty.instances.clone());
        grid.refresh(&list, &models, wd, 16.0, &mut dirty);
        assert_eq!(grid.made - before, 0, "frame {frame} after the whole refresh: nothing changed, no row made (still named: {named:?})");
    }
}
