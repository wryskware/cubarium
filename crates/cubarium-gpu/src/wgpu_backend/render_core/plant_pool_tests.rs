//! REVIEW-RENDER-FIX: two claims of the wave review on the plant feed's resources, each
//! shown on a real device. Finding 6: a buffer `LifeFeed::ensure` replaces must not stay
//! bound in a kernel's cached group (`pass_groups`) after that kernel stops running. Finding
//! 7: once the small-upload pool is full of small sources, an upload larger than every
//! pooled source must not allocate a buffer every frame.
#![forbid(unsafe_code)]

use super::stall_tests::{lib, stand};
use super::*;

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

/// One GPU world frame of the plant work at frame clock `clock`, as `FeedWorld::frame` orders
/// it, finished on the GPU.
fn frame(gpu: &Gpu, f: &mut LifeFeed, clock: f32) {
    let mut e = gpu.encoder("pool test frame");
    f.expire(clock);
    f.record_expand(gpu, &mut e, None).unwrap();
    f.record_canopy(gpu, &mut e, clock, None).unwrap();
    f.record_plant_bytes(gpu, &mut e).unwrap();
    f.record_emit_table(gpu, &mut e, clock).unwrap();
    let at = gpu.queue.submit([e.finish()]);
    gpu.wait(Some(at), std::time::Duration::from_secs(10)).unwrap();
}

/// **A cell buffer the feed outgrew is held by no cached kernel group.** One stand grows (the
/// emitter kernels run on its cells: their groups bind the cell buffers), then settles (they
/// stop running); then stands enough to outgrow the cell buffers arrive settled, so those
/// kernels do not run again. The old `cells`, `original` and `cell_edges` must be bound by no
/// cached group. Rejects a grow that leaves the kernels' groups as they were (each old buffer
/// kept alive, VRAM and all, until its kernel happens to run).
#[test]
fn a_buffer_the_feed_outgrew_is_held_by_no_cached_kernel_group() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(LifeTiming { fade_s: 0.2, grow_s: 0.05, jitter: 0.0, colour_fade_s: 0.2 });
    f.upsert(&[stand(0, shape, 4, 4)]);
    frame(&gpu, &mut f, 0.0);
    let mut growing = stand(0, shape, 4, 4);
    growing.prev_fill = [FULL / 2, FULL, FULL, FULL];
    growing.t0 = 1.0;
    f.upsert(&[growing]);
    frame(&gpu, &mut f, 1.0);
    let old = [f.cells.clone(), f.original.clone(), f.cell_edges.clone()];
    assert!(old.iter().all(|b| f.pass_groups.holds(b)), "fixture: the emitter kernels ran on the cell buffers");
    frame(&gpu, &mut f, 40.0);
    frame(&gpu, &mut f, 40.05);
    assert!(f.emit_index_lists().0.is_empty(), "fixture: the stand has settled, no emitter job left");

    // 400 settled stands, 12 cells each: past the first cell capacity (4096 cells).
    let many: Vec<GpuInstance> = (1..=400).map(|i| stand(i, shape, 2 + 3 * (i % 20), 2 + 3 * (i / 20))).collect();
    f.upsert(&many);
    frame(&gpu, &mut f, 41.0);
    assert!(old[0] != f.cells, "fixture: the cell buffers grew");
    for (name, b) in ["cells", "original", "cell_edges"].iter().zip(&old) {
        assert!(!f.pass_groups.holds(b), "a cached kernel group still binds the outgrown `{name}` buffer");
    }
    assert!(gpu.take_errors().is_empty());
}

/// **A full staging pool takes a larger source in place of a small one.** The pool is filled
/// with small (512 B) sources: as many recordings in flight at once as it keeps, all
/// finished. Then five frames each upload 2 KB, more than any pooled source holds: one new
/// source, reused by the other four. Rejects a full pool that drops every larger source on
/// its return (a buffer made and dropped every frame, for good).
#[test]
fn a_full_staging_pool_takes_a_larger_source_in_place_of_a_small_one() {
    let Some(gpu) = open() else { return };
    let dst = storage(&gpu, "pool test target", 4096, wgpu::BufferUsages::empty());
    let mut e = gpu.encoder("pool fill");
    for _ in 0..STAGING_POOL {
        let mut s = Staging::default();
        s.put(&[1u8; 64], &dst);
        s.record(&gpu, &mut e).unwrap();
    }
    let at = gpu.queue.submit([e.finish()]);
    gpu.wait(Some(at), std::time::Duration::from_secs(10)).unwrap();
    let pooled = |gpu: &Gpu| gpu.plant_staging.lock().unwrap().iter().map(|b| b.size()).collect::<Vec<_>>();
    assert_eq!(pooled(&gpu), vec![512; STAGING_POOL], "fixture: the pool is full of small sources");

    let before = gpu.creation_counts().buffers;
    for _ in 0..5 {
        let mut e = gpu.encoder("pool frame");
        let mut s = Staging::default();
        s.put(&[2u8; 2048], &dst);
        s.record(&gpu, &mut e).unwrap();
        let at = gpu.queue.submit([e.finish()]);
        gpu.wait(Some(at), std::time::Duration::from_secs(10)).unwrap();
    }
    let made = gpu.creation_counts().buffers - before;
    assert_eq!(made, 1, "five 2 KB uploads over a pool full of small sources made {made} buffers");
    let sizes = pooled(&gpu);
    assert_eq!(sizes.len(), STAGING_POOL, "the pool keeps its bound: {sizes:?}");
    assert!(gpu.take_errors().is_empty());
}
