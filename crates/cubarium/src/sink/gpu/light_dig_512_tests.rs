//! DIG-512-TESTS: the sky worker's reused terrain buffers ([`SkyWorker::submit`] copies into a
//! buffer the thread handed back) never give a bake a stale terrain.
//!
//! Oracle: each plane equals the whole bake ([`sky_plane`]) of the terrain submitted under its
//! id. Waits poll the worker's channel against a deadline, never a guessed sleep.
#![forbid(unsafe_code)]

use super::*;
use std::time::Instant;

fn whole(c: &Config, m: &[Material]) -> Vec<u8> {
    let mut out = vec![0u8; m.len()];
    sky_plane(c, m, 2, &mut out);
    out
}

/// Ground one to three rows deep and a roof slab three rows under the top over x 4..12.
fn ground(c: &Config) -> Vec<Material> {
    let mut m = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 0..1 + (x + 2 * z) % 3 {
                m[c.index(x.into(), y, z)] = Material::Soil;
            }
        }
    }
    for x in 4..12.min(c.width as i64) {
        for z in 1..c.depth - 1 {
            m[c.index(x, c.height - 3, z)] = Material::Rock;
        }
    }
    m
}

/// **Edits submitted in quick succession, and after them a smaller world and the first again,
/// each bake its own terrain.** A roof holed (edit 1) and at once a pit dug far from it (edit 2,
/// on edit 1's terrain), submitted back to back while the worker may still be on the first plane;
/// then a terrain of another, smaller shape and the first shape refilled, each submitted once the
/// plane before it landed, so the worker's handed-back buffers are reused for a different size and
/// for different cells. Every plane handed out equals its own terrain's whole bake, the last plane
/// before the shape change is edit 2's, and edit 1's plane (if handed out) is never edit 2's.
/// Rejects a reused buffer not cleared to the new terrain (stale cells, or the old length kept).
#[test]
fn sky_worker_reused_buffers_bake_each_submitted_terrain() {
    let a = Config { width: 16, height: 9, depth: 5, ..Config::default() };
    let t0 = ground(&a);
    let mut t1 = t0.clone();
    for x in 6..9 {
        t1[a.index(x, 6, 2)] = Material::Air;
    }
    let mut t2 = t1.clone();
    for y in 0..2 {
        t2[a.index(14, y, 3)] = Material::Air;
    }
    let small = Config { width: 8, height: 6, depth: 3, ..Config::default() };
    let s0 = ground(&small);
    let planes = [whole(&a, &t0), whole(&a, &t1), whole(&a, &t2)];
    assert!(planes[0] != planes[1] && planes[1] != planes[2], "fixture: each edit moves the sky plane");

    let mut worker = SkyWorker::with_threads(2, false);
    let next = |worker: &mut SkyWorker, what: &str| -> (u64, Vec<u8>) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(Instant::now() < deadline, "{what}: no plane landed");
            if worker.wait(Duration::from_millis(20))
                && let Some(got) = worker.poll()
            {
                return got;
            }
        }
    };
    worker.submit(0, &a, &t0);
    let (id, plane) = next(&mut worker, "the first plane");
    assert_eq!(id, 0);
    assert!(plane == planes[0], "the first plane is its terrain's whole bake");
    // Back to back: the worker gets edit 1 in the buffer it handed back, edit 2 in another.
    worker.submit(1, &a, &t1);
    worker.submit(2, &a, &t2);
    loop {
        let (id, plane) = next(&mut worker, "edit 2's plane");
        assert!(id == 1 || id == 2, "an id never submitted: {id}");
        assert!(plane == planes[id as usize], "plane {id} is not its own terrain's whole bake");
        if id == 2 {
            break;
        }
    }
    worker.submit(3, &small, &s0);
    let (id, plane) = next(&mut worker, "the small world's plane");
    assert_eq!(id, 3);
    assert!(plane == whole(&small, &s0), "the smaller world's plane, from a reused larger buffer");
    worker.submit(4, &a, &t0);
    let (id, plane) = next(&mut worker, "the first terrain again");
    assert_eq!(id, 4);
    assert!(plane == planes[0], "the first terrain again, from a reused smaller buffer");
}
