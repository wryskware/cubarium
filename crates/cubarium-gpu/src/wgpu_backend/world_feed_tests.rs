//! RF-WORLD checkpoint 1: the scatter and the whole upload. Oracle: the plan's rule (§4.1,
//! §5.1) applied to a CPU copy of the lanes: a lane record replaces its byte of the cell's
//! terrain word, a mark record the whole mark word, and nothing else changes. The device
//! tests skip where no GPU device opens.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::brick_of;
use crate::wgpu_backend::upload::UploadRing;

fn device() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

/// Partial bricks on every axis: 2 × 1 × 3 bricks.
const DIMS: (u32, u32, u32) = (9, 5, 17);
const N: u32 = DIMS.0 * DIMS.1 * DIMS.2;

fn feed(gpu: &Gpu) -> WorldFeed {
    WorldFeed::new(gpu, DIMS, false, &[FeedMaterial::of_code(1, true)]).expect("a feed")
}

/// A fixed scramble of `i`, for fill values.
fn mix(i: u32) -> u32 {
    (i ^ 0x5bd1_e995).wrapping_mul(0x9E37_79B1).rotate_left(13)
}

/// One frame through a fresh ring of `slot` bytes: `f` records into it, then it is submitted
/// and waited for. The one-shot buffers it took.
fn frame(gpu: &Gpu, slot: u64, f: impl FnOnce(&mut wgpu::CommandEncoder, &mut Upload<'_>)) -> u64 {
    let mut ring = UploadRing::new(gpu, slot, 1);
    let mut encoder = gpu.encoder("feed test frame");
    let mut up = ring.begin(gpu, 0).expect("a slot");
    f(&mut encoder, &mut up);
    up.finish(&mut encoder);
    let submission = gpu.queue.submit([encoder.finish()]);
    gpu.wait(Some(submission), Duration::from_secs(20)).expect("the frame finished");
    ring.spilled().buffers
}

fn apply(gpu: &Gpu, feed: &mut WorldFeed, slot: u64) -> u64 {
    frame(gpu, slot, |e, up| feed.record_apply(gpu, e, up).expect("applied"))
}

/// The plan's rule on a CPU copy.
fn apply_cpu(terrain: &mut [u32], marks: &mut [u32], lanes: &LaneLists, m: &MarkList) {
    for (list, lane) in [(&lanes.material, Lane::Material), (&lanes.water, Lane::Water), (&lanes.pore, Lane::Pore)] {
        for (&c, &v) in list.cells.iter().zip(&list.vals) {
            let t = &mut terrain[c as usize];
            *t = *t & !(0xFF << lane.shift()) | u32::from(v) << lane.shift();
        }
    }
    for (&c, &w) in m.cells.iter().zip(&m.words) {
        marks[c as usize] = w;
    }
}

fn list(cells: &[u32], salt: u32) -> LaneList {
    LaneList { cells: cells.to_vec(), vals: cells.iter().map(|&c| mix(c + salt) as u8).collect() }
}

/// Both lanes filled whole with scrambled words, in one frame.
fn fill(gpu: &Gpu, feed: &mut WorldFeed) -> (Vec<u32>, Vec<u32>) {
    let terrain: Vec<u32> = (0..N).map(|i| mix(i) & 0x00FF_FFFF).collect();
    let marks: Vec<u32> = (0..N).map(|i| mix(i + N)).collect();
    frame(gpu, 1 << 20, |e, up| {
        feed.upload_whole(gpu, e, up, &[WholeSlice::Terrain { first: 0, words: &terrain }, WholeSlice::Marks { first: 0, words: &marks }])
            .expect("whole")
    });
    (terrain, marks)
}

fn dirty_of(cells: impl IntoIterator<Item = u32>) -> Vec<u32> {
    let (bw, bh, bd) = brick_dims(DIMS.0, DIMS.1, DIMS.2);
    let mut bits = vec![0u32; (bw * bh * bd).div_ceil(32) as usize];
    for c in cells {
        let (x, y, z) = (c % DIMS.0, c / DIMS.0 % DIMS.1, c / (DIMS.0 * DIMS.1));
        let b = brick_of(DIMS.0, DIMS.1, x, y, z);
        bits[(b / 32) as usize] |= 1 << (b % 32);
    }
    bits
}

/// Lists over one world: four neighbouring cells in one list (their bytes share a list
/// word), two lanes of one cell, the first and the last cell, and a mark deleted.
fn mixed_lists() -> (LaneLists, MarkList) {
    let last = N - 1;
    let lanes = LaneLists {
        material: list(&[0, 1, 2, 3, 40, last], 1),
        water: list(&[2, 41, 300, last], 2),
        pore: list(&[1, 3, 100, 101, 102, 103, 104], 3),
    };
    let marks = MarkList { cells: vec![0, 2, 50, last], words: vec![0xDEAD_BEEF, 0, 7, 1 << 24] };
    (lanes, marks)
}

#[test]
fn lists_write_exactly_their_bytes() {
    let Some(gpu) = device() else { return };
    let mut feed = feed(&gpu);
    let (mut terrain, mut marks) = fill(&gpu, &mut feed);
    let (lanes, m) = mixed_lists();
    feed.stage(&lanes, &m).expect("staged");
    apply(&gpu, &mut feed, 1 << 20);
    apply_cpu(&mut terrain, &mut marks, &lanes, &m);
    assert_eq!(feed.read_terrain(&gpu).unwrap(), terrain);
    assert_eq!(feed.read_marks(&gpu).unwrap(), marks);
}

/// Each lane alone over every cell of the world: its own byte everywhere, the others kept.
#[test]
fn each_lane_alone_keeps_the_others() {
    let Some(gpu) = device() else { return };
    let mut feed = feed(&gpu);
    let (mut terrain, mut marks) = fill(&gpu, &mut feed);
    let all: Vec<u32> = (0..N).collect();
    for k in 0..4 {
        let mut lanes = LaneLists::default();
        let mut m = MarkList::default();
        match k {
            0 => lanes.material = list(&all, 10),
            1 => lanes.water = list(&all, 11),
            2 => lanes.pore = list(&all, 12),
            _ => m = MarkList { cells: all.clone(), words: all.iter().map(|&c| mix(c + 13)).collect() },
        }
        feed.stage(&lanes, &m).expect("staged");
        apply(&gpu, &mut feed, 1 << 20);
        apply_cpu(&mut terrain, &mut marks, &lanes, &m);
        assert_eq!(feed.read_terrain(&gpu).unwrap(), terrain, "lane {k}");
        assert_eq!(feed.read_marks(&gpu).unwrap(), marks, "lane {k}");
    }
}

#[test]
fn empty_lists_change_nothing() {
    let Some(gpu) = device() else { return };
    let mut feed = feed(&gpu);
    feed.stage(&LaneLists::default(), &MarkList::default()).expect("staged");
    assert_eq!(feed.staged(), 0);
    apply(&gpu, &mut feed, 1024);
    assert!(feed.read_terrain(&gpu).unwrap().iter().all(|&t| t == 0));
    assert!(feed.read_marks(&gpu).unwrap().iter().all(|&t| t == 0));
    assert!(feed.read_dirty(&gpu).unwrap().iter().all(|&t| t == 0));
}

/// A 256-byte slot: the lists and params straddle its end and go on in a one-shot buffer.
#[test]
fn lists_past_the_ring_slot_land() {
    let Some(gpu) = device() else { return };
    let mut feed = feed(&gpu);
    let (mut terrain, mut marks) = fill(&gpu, &mut feed);
    let odd: Vec<u32> = (0..N).filter(|c| c % 3 != 1).collect();
    let lanes = LaneLists { material: list(&odd, 20), water: list(&odd[5..], 21), pore: list(&odd[..200], 22) };
    let m = MarkList { cells: odd.clone(), words: odd.iter().map(|&c| mix(c + 23)).collect() };
    feed.stage(&lanes, &m).expect("staged");
    let spilled = apply(&gpu, &mut feed, 256);
    assert!(spilled >= 1, "the lists took no one-shot buffer");
    apply_cpu(&mut terrain, &mut marks, &lanes, &m);
    assert_eq!(feed.read_terrain(&gpu).unwrap(), terrain);
    assert_eq!(feed.read_marks(&gpu).unwrap(), marks);
}

/// Every record ORs its brick's bit and no other brick's, on a feed with none dirty.
#[test]
fn records_dirty_exactly_their_bricks() {
    let Some(gpu) = device() else { return };
    let mut feed = feed(&gpu);
    let (lanes, m) = mixed_lists();
    feed.stage(&lanes, &m).expect("staged");
    apply(&gpu, &mut feed, 1 << 20);
    let cells = [&lanes.material.cells, &lanes.water.cells, &lanes.pore.cells, &m.cells].into_iter().flatten().copied();
    assert_eq!(feed.read_dirty(&gpu).unwrap(), dirty_of(cells));
}

/// Whole slices of uneven sizes (and one byte lane), then lists: the same as the lists
/// applied to a CPU copy of the slices. Every brick the slices covered is dirty.
#[test]
fn whole_slices_then_lists_equal_the_cpu_copy() {
    let Some(gpu) = device() else { return };
    let mut feed = feed(&gpu);
    let mut terrain: Vec<u32> = (0..N).map(|i| mix(i + 77) & 0x00FF_FFFF).collect();
    let mut marks: Vec<u32> = (0..N).map(|i| mix(i + 99)).collect();
    let water: Vec<u8> = (0..301).map(|i| mix(i + 5) as u8).collect();
    let (a, b) = (101usize, 333usize);
    frame(&gpu, 512, |e, up| {
        feed.upload_whole(
            &gpu,
            e,
            up,
            &[
                WholeSlice::Terrain { first: 0, words: &terrain[..a] },
                WholeSlice::Marks { first: 0, words: &marks[..b] },
                WholeSlice::Terrain { first: a as u32, words: &terrain[a..b] },
                WholeSlice::Marks { first: b as u32, words: &marks[b..] },
                WholeSlice::Terrain { first: b as u32, words: &terrain[b..] },
                WholeSlice::Byte { lane: Lane::Water, first: 222, bytes: &water },
            ],
        )
        .expect("whole")
    });
    for (k, &v) in water.iter().enumerate() {
        let t = &mut terrain[222 + k];
        *t = *t & !0xFF00 | u32::from(v) << 8;
    }
    assert_eq!(feed.read_terrain(&gpu).unwrap(), terrain);
    assert_eq!(feed.read_marks(&gpu).unwrap(), marks);
    assert_eq!(feed.read_dirty(&gpu).unwrap(), dirty_of(0..N));
    let (lanes, m) = mixed_lists();
    feed.stage(&lanes, &m).expect("staged");
    apply(&gpu, &mut feed, 512);
    apply_cpu(&mut terrain, &mut marks, &lanes, &m);
    assert_eq!(feed.read_terrain(&gpu).unwrap(), terrain);
    assert_eq!(feed.read_marks(&gpu).unwrap(), marks);
}

/// Two versions staged before one frame: the later one's bytes win.
#[test]
fn a_later_staged_list_wins() {
    let Some(gpu) = device() else { return };
    let mut feed = feed(&gpu);
    let one = LaneLists { water: LaneList { cells: vec![5, 6], vals: vec![1, 2] }, ..Default::default() };
    let two = LaneLists { water: LaneList { cells: vec![6, 7], vals: vec![3, 4] }, ..Default::default() };
    feed.stage(&one, &MarkList { cells: vec![5], words: vec![9] }).unwrap();
    feed.stage(&two, &MarkList { cells: vec![5], words: vec![10] }).unwrap();
    assert_eq!(feed.staged(), 2);
    apply(&gpu, &mut feed, 1024);
    let t = feed.read_terrain(&gpu).unwrap();
    assert_eq!(&t[5..8], &[1 << 8, 3 << 8, 4 << 8]);
    assert_eq!(feed.read_marks(&gpu).unwrap()[5], 10);
}

#[test]
fn a_failed_mark_growth_preserves_the_previous_lane_for_retry() {
    let Some(gpu) = device() else { return };
    let mut feed = WorldFeed::new(&gpu, (129, 5, 7), false, &[]).unwrap();
    let lanes = LaneLists::default();
    feed.stage(&lanes, &MarkList { cells: vec![0], words: vec![17] }).unwrap();
    apply(&gpu, &mut feed, 1024);
    let previous = feed.marks().clone();
    let mut expected = vec![0u32; 129 * 5 * 7];
    expected[0] = 17;
    let cells: Vec<u32> = (0..=128).step_by(4).collect();
    let mut edits = MarkList { words: vec![1; cells.len()], cells };
    edits.words[0] = 0;
    feed.stage(&lanes, &edits).unwrap();
    gpu.set_fail_hook(Some(std::sync::Arc::new(|_, label, _| label == "feed mark lane")));
    frame(&gpu, 1024, |e, up| assert!(feed.record_apply(&gpu, e, up).is_err()));
    gpu.set_fail_hook(None);
    assert_eq!(feed.marks(), &previous);
    assert_eq!(feed.read_marks(&gpu).unwrap(), expected);

    feed.stage(&lanes, &edits).unwrap();
    apply(&gpu, &mut feed, 1024);
    apply_cpu(&mut [], &mut expected, &lanes, &edits);
    assert_eq!(feed.read_marks(&gpu).unwrap(), expected);
}

#[test]
fn sparse_marks_survive_growth_recycling_and_clear_in_submission_order() {
    let Some(gpu) = device() else { return };
    let mut feed = WorldFeed::new(&gpu, (129, 5, 7), false, &[]).unwrap();
    let lanes = LaneLists::default();
    let mut expected = vec![0u32; 129 * 5 * 7];
    // Fill one page, then grow past the initial allocation in the *same* encoder.
    feed.stage(&lanes, &MarkList { cells: vec![0], words: vec![u32::MAX] }).unwrap();
    expected[0] = u32::MAX;
    let cells: Vec<u32> = (4..=128).step_by(4).collect();
    for &cell in &cells { expected[cell as usize] = 9; }
    feed.stage(&lanes, &MarkList { words: vec![9; cells.len()], cells }).unwrap();
    apply(&gpu, &mut feed, 256);
    assert_eq!(feed.read_marks(&gpu).unwrap(), expected);

    let last = expected.len() as u32 - 1;
    feed.stage(&lanes, &MarkList { cells: vec![0], words: vec![0] }).unwrap();
    feed.stage(&lanes, &MarkList { cells: vec![last], words: vec![17] }).unwrap();
    apply(&gpu, &mut feed, 256);
    expected[0] = 0;
    expected[last as usize] = 17;
    assert_eq!(feed.read_marks(&gpu).unwrap(), expected);

    feed.stage(&lanes, &MarkList { cells: vec![5], words: vec![99] }).unwrap();
    frame(&gpu, 256, |e, up| {
        feed.clear_marks(e, up).unwrap();
        feed.record_apply(&gpu, e, up).unwrap();
    });
    expected.fill(0);
    expected[5] = 99;
    assert_eq!(feed.read_marks(&gpu).unwrap(), expected);
}

/// A grid two groups wide: the scatter's second dimension covers every record once.
#[test]
fn the_second_grid_dimension_covers_every_record() {
    let Some(gpu) = device() else { return };
    let mut feed = feed(&gpu);
    feed.max_groups = 2;
    let (mut terrain, mut marks) = fill(&gpu, &mut feed);
    let all: Vec<u32> = (0..N).collect();
    let lanes = LaneLists { material: list(&all, 30), water: list(&all, 31), pore: list(&all[..10], 32) };
    let m = MarkList { cells: all.clone(), words: all.iter().map(|&c| mix(c + 33)).collect() };
    assert!(feed.grid(lanes.material.cells.len() as u32 * 2).1 > 1);
    feed.stage(&lanes, &m).unwrap();
    apply(&gpu, &mut feed, 1 << 20);
    apply_cpu(&mut terrain, &mut marks, &lanes, &m);
    assert_eq!(feed.read_terrain(&gpu).unwrap(), terrain);
    assert_eq!(feed.read_marks(&gpu).unwrap(), marks);
}

#[test]
fn bad_lists_stage_nothing() {
    let Some(gpu) = device() else { return };
    let mut feed = feed(&gpu);
    let bad = [
        LaneList { cells: vec![1, 2], vals: vec![1] },
        LaneList { cells: vec![2, 1], vals: vec![1, 1] },
        LaneList { cells: vec![3, 3], vals: vec![1, 1] },
        LaneList { cells: vec![N], vals: vec![1] },
    ];
    for l in bad {
        let lanes = LaneLists { pore: l.clone(), ..Default::default() };
        assert!(feed.stage(&lanes, &MarkList::default()).is_err(), "{l:?}");
    }
    assert!(feed.stage(&LaneLists::default(), &MarkList { cells: vec![0], words: vec![] }).is_err());
    assert_eq!(feed.staged(), 0);
}

#[test]
fn a_material_code_packs_as_the_texel_does() {
    let rock = FeedMaterial::of_code(2, false);
    assert_eq!((rock.r, rock.a), (2, 0));
    let wall = FeedMaterial::of_code(4, false);
    assert_eq!((wall.r, wall.a), (2, crate::voxel::BUILT_WALL));
    assert_eq!(terrain_word(3, 0x80, 0xFF), 0x00FF_8003);
}

#[path = "world_feed_independent_tests.rs"]
mod independent_tests;
