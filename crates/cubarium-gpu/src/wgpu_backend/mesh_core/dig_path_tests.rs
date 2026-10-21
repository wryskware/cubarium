//! DIG-PATH-TESTS: independent checks of DIG-PATH's mesh pool changes (Astra's review R3, D5).
//!
//! Contract: a chunk that outgrows its slot takes a freed slot before growing the pool; repeated
//! grow/shrink keeps the pool bounded; the pool always holds what a fresh mesh of the cells
//! gives; the frame path's remesh (`RenderCore::sync_meshes_queued`) issues no blocking GPU wait
//! (the tools' `sync_meshes` may), and the frame drawn after it is a fresh core's.
//!
//! Oracles: `MeshCore::fresh_meshes` (every chunk meshed afresh from the core's CPU-side cells)
//! against the pool read back; the pool's own length (`used`) and size (`capacity`); a fresh
//! render core drawing the same world. Waits are counted by `Gpu::waits` (every blocking wait
//! in `mesh_core` goes through `Gpu::wait`). GPU tests skip without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::target::Headless;
use crate::voxel::{SLOW_PLANES, VoxelParams, VoxelStaging, VoxelStyle, VoxelTexel, VoxelTextures, write_upload};
use crate::wgpu_backend::render_core::{CoreCamera, CoreLook, MESH_4X, RenderCore, TileBox};

const W: u32 = 48;
const H: u32 = 16;
const D: u32 = 16;
const PIC: (u32, u32) = (96, 64);

fn params() -> VoxelParams {
    VoxelParams {
        width: W,
        height: H,
        depth: D,
        base: 100,
        raster_w: W * 4,
        raster_h: 120,
        lit: true,
        bedrock: [0.30, 0.22, 0.18],
        rock: [0.50, 0.44, 0.38],
        soil: [0.22, 0.40, 0.18],
        sky: [0.20, 0.30, 0.60],
        sky_horizon: [0.65, 0.50, 0.40],
        sky_gradient: true,
        sun: [0.4472, 0.7937, -0.4123],
        light: [1.0, 0.95, 0.85],
        ..crate::voxel::tests::params()
    }
}

fn idx(x: u32, y: u32, z: u32) -> usize {
    VoxelStaging::index(W, H, x, y, z)
}

fn rock() -> VoxelTexel {
    VoxelTexel::pack(2, 0, 0.0, true, 0.0, 0)
}

/// A floor (y 0..2) everywhere; chunk 0 (x 0..16) rough: a checkerboard of pillars 1–4 tall, so
/// its mesh is far larger than a flat chunk's; chunks 1 and 2 (x 16..48) flat.
fn world() -> Vec<VoxelTexel> {
    let mut cells = vec![VoxelTexel::default(); (W * H * D) as usize];
    for z in 0..D {
        for x in 0..W {
            cells[idx(x, 0, z)] = rock();
            cells[idx(x, 1, z)] = rock();
            if x < 16 && (x + z) % 2 == 0 {
                for y in 2..2 + 1 + (x * 7 + z * 3) % 4 {
                    cells[idx(x, y, z)] = rock();
                }
            }
        }
    }
    cells
}

struct Rig {
    gpu: Gpu,
    r: VoxelRenderer,
    target: Headless,
    key: u64,
}

fn rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = params();
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

impl Rig {
    /// Stage `cells` whole and draw a walk frame, which uploads them.
    fn load(&mut self, cells: &[VoxelTexel]) {
        self.key += 1;
        let p = self.r.params();
        let ok = self.r.stage([self.key; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
            st.roof.fill(0);
            st.glyphs.fill(0);
            st.sky.fill(255);
            st.canopy.fill(0);
            st.glow.fill(0);
            st.styles[1] = VoxelStyle::new([0.7, 0.2, 0.1], [0.7, 0.2, 0.1], [0.7, 0.2, 0.1]);
        });
        assert!(ok, "no staging slot free");
        self.r.force_look_for_test(crate::weather::noon(&p));
        self.target.draw(&self.gpu, &mut self.r, ()).expect("walk frame");
    }
}

/// The pool read back is a fresh mesh of the core's cells, chunk by chunk.
fn pool_is_fresh(gpu: &Gpu, mesh: &MeshCore, what: &str) {
    let pool = mesh.read_meshes(gpu).expect("read the pool");
    let fresh = mesh.fresh_meshes();
    assert_eq!(pool.len(), fresh.len());
    for (i, (p, f)) in pool.iter().zip(&fresh).enumerate() {
        assert!(p.positions == f.positions && p.faces == f.faces, "{what}: chunk {i}: the pool's {} quads are not a fresh mesh's {}", p.positions.len() / 4, f.positions.len() / 4);
    }
    assert!(mesh.used <= mesh.capacity, "{what}: the pool's length {} passes its capacity {}", mesh.used, mesh.capacity);
}

/// **A chunk that outgrows its slot takes a freed slot before the pool's end; a second takes the
/// rest of it; and many grow/shrink rounds keep the pool's length fixed, never repacking.** The
/// rough chunk 0 is roughened further (cubes set floating over it): it outgrows its tight slot (laid
/// by the first build) and moves, freeing a slot far larger than a flat chunk's mesh. A pit dug in
/// flat chunk 1, then one in flat chunk 2: each outgrows its own tight slot, and the pool's length
/// does not move (both fit in chunk 0's old slot). Then 8 rounds alternate two states (each
/// round: chunk 0's cubes taken away or set again, chunks 1 and 2 a pit moved between two places): the
/// pool's size never changes (no repack), its length is the same after every round as after the
/// first two, and the pool is a fresh mesh of the cells after every step. Rejects a pool that only
/// grows at its end (the length moves on the first pits), a freed slot handed out twice or its
/// rest at the wrong offset (the pool is not a fresh mesh), and growth that never settles.
#[test]
fn a_grown_chunk_reuses_a_freed_slot_and_the_pool_stays_bounded() {
    let Some(mut rig) = rig() else { return };
    let cells = world();
    rig.load(&cells);
    let core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
    // On the core's own pipelines (compiled once with it).
    let mut mesh = MeshCore::with_pipelines(&rig.gpu, &rig.r, core.bricks(), core.sky_cut(), core.mesh_pipelines().clone()).expect("mesh core");
    assert_eq!(mesh.chunk_count(), 3, "48 x 16 x 16 in chunks of 16");
    pool_is_fresh(&rig.gpu, &mesh, "first build");
    let quads = |m: &MeshCore, i: usize| m.fresh_meshes()[i].positions.len() / 4;
    let (rough, flat) = (quads(&mesh, 0), quads(&mesh, 1));
    assert!(rough > 4 * flat + 64, "the fixture's rough chunk ({rough} quads) is not far larger than a flat one ({flat})");
    let capacity = mesh.capacity;

    // Single cubes floating over chunk 0, none touching another (so no face merges with
    // another's; interior cells only: no other chunk touched): 49 x 6 quads, well past the
    // rough chunk's slot.
    let cubes: Vec<[u32; 3]> = (1..15).step_by(2).flat_map(|x| (1..15).step_by(2).map(move |z| [x, 10, z])).collect();
    // All of them set in the meshes' copy, then one remesh of chunk 0 (as one dig order).
    let set_cubes = |mesh: &mut MeshCore, present: bool| -> Remesh {
        for &[x, y, z] in &cubes {
            mesh.solid.set(x, y, z, present);
        }
        mesh.remesh(&rig.gpu, &[0]).expect("remesh")
    };
    let before = mesh.used;
    let r = set_cubes(&mut mesh, true);
    assert!(r.moved >= 1 && mesh.used > before, "roughening chunk 0 did not move it to the pool's end (moved {}, used {before} -> {})", r.moved, mesh.used);
    pool_is_fresh(&rig.gpu, &mesh, "chunk 0 roughened");
    assert_eq!(mesh.capacity, capacity, "roughening chunk 0 repacked the pool");

    for (what, cell) in [("a pit in chunk 1", [24, 1, 8]), ("a pit in chunk 2", [40, 1, 8])] {
        let used = mesh.used;
        let r = mesh.dig(&rig.gpu, cell, false).expect("dig");
        assert_eq!(r.moved, 1, "{what}: the flat chunk's tight slot held its grown mesh (the fixture did not make it move)");
        assert_eq!(mesh.used, used, "{what}: the grown chunk went to the pool's end ({used} -> {}) with chunk 0's old slot free", mesh.used);
        assert_eq!(mesh.capacity, capacity, "{what}: repacked");
        pool_is_fresh(&rig.gpu, &mesh, what);
    }

    let mut settled = None;
    for round in 0..8 {
        let odd = round % 2 == 1;
        set_cubes(&mut mesh, odd);
        for (a, b) in [([24, 1, 8], [27, 1, 5]), ([40, 1, 8], [37, 1, 11])] {
            let (dig, fill) = if odd { (a, b) } else { (b, a) };
            mesh.dig(&rig.gpu, fill, true).expect("fill");
            mesh.dig(&rig.gpu, dig, false).expect("dig");
        }
        let what = format!("round {round}");
        pool_is_fresh(&rig.gpu, &mesh, &what);
        assert_eq!(mesh.capacity, capacity, "{what}: the pool was repacked");
        if round == 1 {
            settled = Some(mesh.used);
        }
        if let Some(s) = settled {
            assert_eq!(mesh.used, s, "{what}: the pool's length grew from {s} to {} on a repeating cycle", mesh.used);
        }
    }
    assert!(rig.gpu.take_errors().is_empty(), "GPU validation errors");
}

/// **The frame path's remesh after a dig waits on nothing; the tools' path does; and the frame
/// drawn after the unwaited remesh is a fresh core's.** A render core on the mesh primary,
/// built and drawn once (its first build may wait). A pillar is dug from chunk 0 and a block set
/// on chunk 1's floor, uploaded by a walk frame and recorded into an encoder (`record_tiles`, no
/// wait): `sync_meshes_queued` remeshes (chunks > 0) with no wait through the hook. The same
/// edit back through `sync_meshes` waits (so the hook sees this path's waits at all). The frame
/// after the queued remesh equals a new core's frame of the edited world. Rejects a frame-path
/// remesh that still waits on the queue, and queued writes that land after the raster reads them.
#[test]
fn the_frame_paths_remesh_waits_on_nothing_and_draws_a_fresh_cores_picture() {
    let Some(mut rig) = rig() else { return };
    let look = CoreLook { primary: MESH_4X, ..CoreLook::default() };
    let view = CoreCamera::orthographic([24.0, 3.0, 8.0], 0.0, 60.0, 34.0).view(PIC);
    let a = world();
    rig.load(&a);
    let mut core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
    core.sync_meshes(&rig.gpu, &rig.r, &a).expect("first build");
    let (before, _) = core.render(&rig.gpu, &rig.r, &view, look, PIC).expect("frame");

    let mut b = a.clone();
    for y in 2..6 {
        b[idx(4, y, 4)] = VoxelTexel::default();
    }
    b[idx(20, 2, 6)] = rock();
    b[idx(20, 3, 6)] = rock();
    let tiles = [TileBox { x: 0..24, z: 0..8 }];
    rig.load(&b);
    let mut encoder = rig.gpu.encoder("dig");
    core.record_tiles(&rig.gpu, &mut encoder, Some(&tiles));
    rig.gpu.queue.submit([encoder.finish()]);
    let waits = rig.gpu.waits();
    let remesh = core.sync_meshes_queued(&rig.gpu, &rig.r, &b).expect("queued remesh").expect("the mesh primary remeshes");
    assert!(remesh.chunks > 0, "the dig remeshed no chunk");
    assert_eq!(rig.gpu.waits(), waits, "the frame path's remesh waited on the GPU {} times", rig.gpu.waits() - waits);
    let (after, _) = core.render(&rig.gpu, &rig.r, &view, look, PIC).expect("frame");

    let mut fresh = RenderCore::new(&rig.gpu, &rig.r).expect("fresh core");
    fresh.sync_meshes(&rig.gpu, &rig.r, &b).expect("fresh build");
    let (want, _) = fresh.render(&rig.gpu, &rig.r, &view, look, PIC).expect("fresh frame");
    let px = |a: &[u8], b: &[u8]| a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p != q).count();
    let colours: std::collections::BTreeSet<&[u8]> = before.chunks_exact(4).collect();
    assert!(colours.len() > 8, "the fixture's picture is nearly flat ({} colours)", colours.len());
    assert!(px(&before, &want) > 0, "the dig shows nowhere in view");
    assert_eq!(px(&after, &want), 0, "after the queued remesh the frame differs from a fresh core's in {} px", px(&after, &want));

    // The tools' path on the same core: the edit undone, synced and waited for.
    rig.load(&a);
    let mut encoder = rig.gpu.encoder("undo");
    core.record_tiles(&rig.gpu, &mut encoder, Some(&tiles));
    rig.gpu.queue.submit([encoder.finish()]);
    let waits = rig.gpu.waits();
    core.sync_meshes(&rig.gpu, &rig.r, &a).expect("waited remesh");
    assert!(rig.gpu.waits() > waits, "the tools' remesh made no wait through the hook: it cannot see this path's waits");
    assert!(rig.gpu.take_errors().is_empty(), "GPU validation errors");
}

// --- the pool's plan and its freed slots (pure) ---------------------------------------------------

/// **The pool's preflight (R3) takes a plan that fits the buffer limit exactly and refuses one
/// byte less, a count past a `u32`, and arithmetic that would overflow, without panicking.** The
/// plan's own size (12 bytes a vertex) is the limit it must fit; a plan holds at least the meshed
/// vertices and a quarter spare.
#[test]
fn the_pool_plan_fits_the_buffer_limit_at_and_refuses_it_over() {
    for total in [0u64, 1, 4000, 1 << 20] {
        let c = u64::from(pool_plan(total, u64::MAX).expect("no limit to speak of"));
        assert!(c >= total + total / 4, "{total} vertices planned in {c}: no quarter spare");
        assert_eq!(pool_plan(total, c * 12).ok(), Some(c as u32), "{total}: a plan of exactly the limit's bytes is refused");
        assert!(pool_plan(total, c * 12 - 1).is_err(), "{total}: a plan one byte over the limit is taken");
    }
    assert!(pool_plan(u64::from(u32::MAX), u64::MAX).is_err(), "a pool past a u32's count of vertices is taken");
    for total in [u64::MAX, u64::MAX / 12, u64::MAX / 5 * 4] {
        assert!(pool_plan(total, u64::MAX).is_err(), "{total} vertices: an overflowing plan is taken");
    }
}

/// **A freed slot of exactly the size asked is taken whole and leaves nothing free behind**; a
/// larger one keeps its rest (based after the taken quads, 4 vertices a quad); none large enough
/// takes nothing and leaves the list as it was.
#[test]
fn an_exact_fit_freed_slot_is_taken_whole() {
    let mut free = vec![(0u32, 10u32), (100, 20)];
    assert_eq!(take_free(&mut free, 10), Some(0), "the exact fit is not taken");
    assert_eq!(free, vec![(100, 20)], "an exact fit left a remnant behind");
    assert_eq!(take_free(&mut free, 5), Some(100));
    assert_eq!(free, vec![(120, 15)], "the larger slot's rest");
    assert_eq!(take_free(&mut free, 16), None, "a slot too small was taken");
    assert_eq!(free, vec![(120, 15)], "a failed take changed the list");
}
