//! REVIEW-RENDER-FIX-TESTS B6, B7: the plant feed's resources on a real device, tested
//! against the package brief's laws, not against the fix's mechanism.
//!
//! B6 (`LifeFeed::ensure`): **every pass draws from the buffer that holds the current
//! records**: after any frame, no cached kernel group binds a buffer the feed has replaced;
//! and **a quiet frame makes no buffer and no bind group**. Checked generically after every
//! frame of a scenario that grows each buffer `ensure` can grow in this world in turn (slots,
//! cells, two at once with the upserts, a grow inside a staged revision) and then shrinks.
//!
//! B7 (`Staging::record`): **the small-upload pool stays bounded** (at most `STAGING_POOL`
//! sources, none larger than the largest pooled upload's source, so the bytes are bounded)
//! **under any mix of sizes, and a repeating workload makes no buffer after its first
//! cycle** (when no frame has more uploads in flight than the pool holds).
#![forbid(unsafe_code)]

use super::stall_tests::{lib, stand};
use super::*;
use std::time::Duration;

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
const WAIT: Duration = Duration::from_secs(10);

/// One world frame of the plant work (`FeedWorld::frame`'s order), finished on the device so
/// the staging pool's sources are back, as in a running app.
fn frame(gpu: &Gpu, f: &mut LifeFeed, clock: f32) {
    let mut e = gpu.encoder("independent pool frame");
    f.expire(clock);
    f.record_expand(gpu, &mut e, None).unwrap();
    f.record_canopy(gpu, &mut e, clock, None).unwrap();
    f.record_plant_bytes(gpu, &mut e).unwrap();
    f.record_emit_table(gpu, &mut e, clock).unwrap();
    let at = gpu.queue.submit([e.finish()]);
    gpu.wait(Some(at), WAIT).unwrap();
}

/// The buffers `ensure` owns (it may replace each), by name.
fn owned(f: &LifeFeed) -> Vec<(&'static str, wgpu::Buffer)> {
    vec![
        ("instances", f.instances.clone()),
        ("offsets", f.offsets.clone()),
        ("upload", f.upload.clone()),
        ("cells", f.cells.clone()),
        ("original", f.original.clone()),
        ("cell_keys", f.cell_keys.clone()),
        ("prev_keys", f.prev_keys.clone()),
        ("cell_edges", f.cell_edges.clone()),
        ("bin_cells", f.bin_cells.clone()),
        ("brick_list", f.brick_list.clone()),
        ("row_of", f.colours.row_of_buf.clone()),
        ("rows", f.colours.rows_buf.clone()),
    ]
}

/// Every buffer the feed has owned; after each frame, those it no longer owns must be bound
/// by no cached kernel group (nor the dirty-brick group).
struct Watch {
    seen: Vec<(&'static str, wgpu::Buffer)>,
    current: Vec<(&'static str, wgpu::Buffer)>,
}

impl Watch {
    fn new(f: &LifeFeed) -> Self {
        Self { seen: owned(f), current: owned(f) }
    }

    /// The law after a frame; returns the names replaced since the last check.
    fn check(&mut self, f: &LifeFeed, when: &str) -> Vec<&'static str> {
        let now = owned(f);
        for (name, old) in &self.seen {
            if now.iter().any(|(_, b)| b == old) {
                continue;
            }
            assert!(!f.pass_groups.holds(old), "{when}: a cached kernel group still binds an outgrown `{name}`");
            if let Some((_, list, _)) = &f.dirty_group {
                assert!(list != old, "{when}: the dirty-brick group still binds an outgrown `{name}`");
            }
        }
        let replaced: Vec<&'static str> =
            now.iter().zip(&self.current).filter(|((_, b), (_, c))| b != c).map(|((n, _), _)| *n).collect();
        for (name, b) in &now {
            if !self.seen.iter().any(|(_, s)| s == b) {
                self.seen.push((name, b.clone()));
            }
        }
        self.current = now;
        replaced
    }
}

/// Buffers and bind groups made by one frame at `clock`.
fn made(gpu: &Gpu, f: &mut LifeFeed, clock: f32) -> (u64, u64) {
    let before = gpu.creation_counts();
    frame(gpu, f, clock);
    let after = gpu.creation_counts();
    (after.buffers - before.buffers, after.bind_groups - before.bind_groups)
}

fn stands(shape: u32, slots: std::ops::Range<u32>) -> Vec<GpuInstance> {
    slots.map(|i| stand(i, shape, 2 + 3 * (i % 20), 2 + 3 * ((i / 20) % 20))).collect()
}

#[test]
fn every_outgrown_plant_buffer_is_let_go_and_a_quiet_frame_makes_nothing() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(LifeTiming { fade_s: 0.2, grow_s: 0.05, jitter: 0.0, colour_fade_s: 0.2 });
    // A stand that grows: the emitter kernels run on the cell buffers and cache their groups;
    // then it settles and they stop running (the kernels a later grow does not re-run).
    f.upsert(&[stand(0, shape, 4, 4)]);
    frame(&gpu, &mut f, 0.0);
    let mut growing = stand(0, shape, 4, 4);
    growing.prev_fill = [FULL / 2, FULL, FULL, FULL];
    growing.t0 = 1.0;
    f.upsert(&[growing]);
    frame(&gpu, &mut f, 1.0);
    assert!(f.pass_groups.holds(&f.cells), "fixture: a kernel group binds the cells");
    frame(&gpu, &mut f, 40.0);
    frame(&gpu, &mut f, 40.05);
    assert!(f.emit_index_lists().0.is_empty(), "fixture: settled");
    let mut w = Watch::new(&f);
    let mut clock = 41.0;
    let quiet = |f: &mut LifeFeed, clock: &mut f32, after: &str| {
        *clock += 1.0;
        let (buffers, groups) = made(&gpu, f, *clock);
        assert_eq!((buffers, groups), (0, 0), "a quiet frame after {after} made (buffers, bind groups)");
    };
    quiet(&mut f, &mut clock, "settling (before any grow)");

    // The slot directory: a stand past the slot capacity.
    f.upsert(&[stand(1500, shape, 30, 30)]);
    clock += 1.0;
    frame(&gpu, &mut f, clock);
    let r = w.check(&f, "slot grow");
    assert!(r.contains(&"instances") && r.contains(&"offsets"), "fixture: the slot grow replaced {r:?}");
    quiet(&mut f, &mut clock, "a slot grow");

    // The cells: 400 settled stands of 12 cells, past the first cell capacity.
    f.upsert(&stands(shape, 1..401));
    clock += 1.0;
    frame(&gpu, &mut f, clock);
    let r = w.check(&f, "cell grow");
    assert!(r.contains(&"cells") && r.contains(&"cell_edges"), "fixture: the cell grow replaced {r:?}");
    quiet(&mut f, &mut clock, "a cell grow");

    // Two grows (three) in one frame: more upserts than the upload holds, past the slot and
    // the cell capacity.
    f.upsert(&stands(shape, 2000..3100));
    clock += 1.0;
    frame(&gpu, &mut f, clock);
    let r = w.check(&f, "upload, slot and cell grow at once");
    assert!(["upload", "instances", "cells"].iter().all(|n| r.contains(n)), "fixture: the frame replaced {r:?}");
    quiet(&mut f, &mut clock, "three grows in one frame");

    // A grow inside a staged revision: a small budget makes the next edit stage over frames.
    f.set_revision_budget(64);
    f.upsert(&stands(shape, 4000..4600));
    let mut grown = Vec::new();
    for step in 0..60 {
        clock += 0.05;
        frame(&gpu, &mut f, clock);
        grown.extend(w.check(&f, &format!("staged revision, frame {step}")));
        if !f.revisions_owed() {
            break;
        }
    }
    assert!(!f.revisions_owed(), "fixture: the staged revision published within 60 frames");
    assert!(grown.contains(&"instances") && grown.contains(&"cells"), "fixture: the staged revision grew {grown:?}");
    quiet(&mut f, &mut clock, "a staged grow");

    // A shrink: stands leave; no record needs a larger buffer.
    f.set_revision_budget(2048);
    f.remove(&(1..401).collect::<Vec<u32>>());
    for step in 0..20 {
        clock += 1.0;
        frame(&gpu, &mut f, clock);
        w.check(&f, &format!("shrink, frame {step}"));
        if !f.revisions_owed() {
            break;
        }
    }
    quiet(&mut f, &mut clock, "a shrink");
    assert!(gpu.take_errors().is_empty());
}

/// The pool's sources' sizes, now.
fn pooled(gpu: &Gpu) -> Vec<u64> {
    gpu.plant_staging.lock().unwrap().iter().map(|b| b.size()).collect()
}

/// The largest source a reusable upload makes: uploads up to 128 KiB are pooled, each in a
/// power-of-two source (`Staging::record`).
const LARGEST_POOLED: u64 = 128 * 1024;

/// One frame: each size a recording of its own, all in one encoder (in flight together),
/// finished. Returns the buffers it made.
fn uploads(gpu: &Gpu, dst: &wgpu::Buffer, sizes: &[u64]) -> u64 {
    let before = gpu.creation_counts().buffers;
    let mut e = gpu.encoder("independent staging frame");
    for &n in sizes {
        let mut s = Staging::default();
        s.put(&vec![7u8; n as usize], dst);
        s.record(gpu, &mut e).unwrap();
    }
    let at = gpu.queue.submit([e.finish()]);
    gpu.wait(Some(at), WAIT).unwrap();
    gpu.creation_counts().buffers - before
}

/// A small seeded generator (xorshift64*), so the random workload replays exactly.
fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    state.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

#[test]
fn the_staging_pool_stays_bounded_and_a_repeating_workload_stops_making_sources() {
    let Some(gpu) = open() else { return };
    let dst = storage(&gpu, "independent staging target", 512 * 1024, wgpu::BufferUsages::empty());
    let k = |n: u64| n * 1024;
    let ascending: Vec<Vec<u64>> = (9..=17).map(|p| vec![1u64 << p]).collect();
    let descending: Vec<Vec<u64>> = ascending.iter().rev().cloned().collect();
    let mut seed = 0x5EED_0B7u64;
    let random: Vec<Vec<u64>> = (0..12)
        .map(|_| {
            let n = 1 + xorshift(&mut seed) % 8;
            (0..n).map(|_| 4 * (1 + xorshift(&mut seed) % (LARGEST_POOLED / 4))).collect()
        })
        .collect();
    let cases: Vec<(&str, Vec<Vec<u64>>)> = vec![
        ("ascending", ascending),
        ("descending", descending),
        ("alternating", vec![vec![600], vec![k(64)], vec![600], vec![k(64)]]),
        // The pool filled by one frame of 32 in flight, then larger ones, fewer at once.
        ("full then larger", vec![vec![512; STAGING_POOL], vec![k(2); 4], vec![k(128)]]),
        // Sizes at the source sizes' edges: exactly a power of two, and one word past it.
        ("equality edge", vec![vec![512; STAGING_POOL], vec![512], vec![516], vec![1024], vec![1028], vec![1024, 1024]]),
        ("random (seeded)", random),
    ];
    let mut wrong = Vec::new();
    for (name, cycle) in &cases {
        gpu.plant_staging.lock().unwrap().clear();
        for lap in 0..3 {
            let mut made = 0;
            for sizes in cycle {
                assert!(sizes.len() <= STAGING_POOL, "fixture: {name} has more in flight than the pool holds");
                made += uploads(&gpu, &dst, sizes);
                let pool = pooled(&gpu);
                if pool.len() > STAGING_POOL || pool.iter().any(|&b| b > LARGEST_POOLED) {
                    wrong.push(format!("{name}, lap {lap}: the pool holds {pool:?}"));
                }
            }
            if lap == 0 {
                assert!(made > 0, "fixture: {name}'s first lap made its sources");
            } else if made > 0 {
                wrong.push(format!("{name}, lap {lap}: made {made} sources after the first lap"));
            }
        }
    }
    // One giant upload (past the pooled sizes): it is not pooled, and the pool keeps its bound.
    gpu.plant_staging.lock().unwrap().clear();
    uploads(&gpu, &dst, &[512; STAGING_POOL]);
    uploads(&gpu, &dst, &[k(256)]);
    let pool = pooled(&gpu);
    if pool.len() > STAGING_POOL || pool.iter().any(|&b| b > LARGEST_POOLED) {
        wrong.push(format!("after a giant upload the pool holds {pool:?}"));
    }
    assert!(wrong.is_empty(), "the staging pool broke its law:\n{}", wrong.join("\n"));
    assert!(gpu.take_errors().is_empty());
}
