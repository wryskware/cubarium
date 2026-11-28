//! APP-STALL-2: the plant work kept as stands change instead of redone every frame. The
//! emitter lists are made again only on a frame after a change, and reach the table on that
//! frame; the fading shade's columns follow a leaving stand and go when its fade ends; and a
//! dense revision that staged while a fade began and ended publishes the canopy a feed that
//! never staged has at the same clock.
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

/// A trunk 3 tall under a 3 × 3 crown (cells 3..12).
fn lib() -> (ShapeLib, u32) {
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let mut cells: Vec<ShapeCell> = (0..3).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: 0 }).collect();
    for dx in -1..=1 {
        for dz in -1..=1 {
            cells.push(ShapeCell { offset: [dx, 3, dz], tag: 0x10, material: 2, rank: 0 });
        }
    }
    let id = lib.push(&cells, 3, None).unwrap();
    (lib, id)
}

/// A settled stand at `(x, z)` shading the columns within 2 of it.
fn stand(slot: u32, shape: u32, x: u32, z: u32) -> GpuInstance {
    let look = pack_look(0, 0, false, false);
    let mut r = GpuInstance {
        slot,
        id: split_id(0x5100 + u64::from(slot)),
        anchor: pack_anchor(x, 2, z),
        site: x | z << 16,
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE | 1 << SPECIES_SHIFT,
        look: look | look << 8,
        fill: [FULL; 4],
        prev_fill: [FULL; 4],
        ..GpuInstance::default()
    };
    r.discs[0] = pack_disc(3, 512, 2, 4);
    r
}

/// One GPU world frame of the plant work at frame clock `clock`, as `FeedWorld::frame`
/// orders it.
fn frame(gpu: &Gpu, f: &mut LifeFeed, clock: f32) {
    let mut e = gpu.encoder("stall test frame");
    f.expire(clock);
    f.record_expand(gpu, &mut e, None).unwrap();
    f.record_canopy(gpu, &mut e, clock, None).unwrap();
    f.record_plant_bytes(gpu, &mut e).unwrap();
    f.record_emit_table(gpu, &mut e, clock).unwrap();
    gpu.queue.submit([e.finish()]);
}

fn timing() -> LifeTiming {
    // A short shade fade inside a long colour fade: a leaving stand stays alive (and
    // drawn) well after its shade has eased out.
    LifeTiming { fade_s: 0.2, grow_s: 0.05, jitter: 0.0, colour_fade_s: 30.0 }
}

#[test]
fn the_emitter_lists_are_made_again_only_after_a_change_and_reach_that_frames_table() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(timing());
    f.upsert(&[stand(1, shape, 10, 10), stand(2, shape, 40, 40)]);
    frame(&gpu, &mut f, 0.0);
    let (jobs, _, cells, _) = f.emit_index_lists();
    assert!(jobs.is_empty() && cells == 0, "settled stands list no emitter jobs");

    // Stand 1 grows a layer (its cells move): listed from the frame that writes it.
    let mut growing = stand(1, shape, 10, 10);
    growing.prev_fill = [FULL / 2, FULL, FULL, FULL];
    growing.t0 = 1.0;
    f.upsert(&[growing]);
    frame(&gpu, &mut f, 1.0);
    let (jobs, edges, cells, buf) = f.emit_index_lists();
    assert_eq!(jobs, [1], "the growing stand reaches the table on the frame it is written");
    assert!(cells > 0 && !edges.is_empty(), "with its cells and its halo's pages");
    let buf = buf.expect("a job buffer");

    // Nothing changes: the same lists and the very same buffer, made once.
    frame(&gpu, &mut f, 1.05);
    let (again, again_edges, again_cells, again_buf) = f.emit_index_lists();
    assert_eq!((again, again_edges.len(), again_cells), (vec![1], edges.len(), cells));
    assert!(again_buf.as_ref() == Some(&buf), "an unchanged frame makes no new job list");

    // A second stand starts moving: both are listed at the next table.
    let mut leaving = stand(2, shape, 40, 40);
    leaving.bits |= BIT_LEAVING;
    leaving.t0 = 1.1;
    f.upsert(&[leaving]);
    frame(&gpu, &mut f, 1.1);
    let (jobs, _, _, buf2) = f.emit_index_lists();
    assert_eq!(jobs, [1, 2]);
    assert!(buf2.as_ref() != Some(&buf), "a changed list is made again");

    // Once both changes land the lists empty (stand 2 is freed, stand 1 settles).
    frame(&gpu, &mut f, 40.0);
    frame(&gpu, &mut f, 40.05);
    let (jobs, edges, cells, _) = f.emit_index_lists();
    assert!(jobs.is_empty() && edges.is_empty() && cells == 0, "{jobs:?}");
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn a_leaving_stands_shade_columns_are_held_while_it_fades_and_go_once_its_fade_ends() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(timing());
    let r = stand(1, shape, 10, 20);
    f.upsert(&[r, stand(2, shape, 50, 50)]);
    frame(&gpu, &mut f, 0.0);
    frame(&gpu, &mut f, 0.05);
    assert!(f.fade_held_columns().is_empty(), "no stand is leaving");

    f.leave(&[1], 1.0);
    frame(&gpu, &mut f, 1.0);
    frame(&gpu, &mut f, 1.05);
    let mut want = Vec::new();
    for dz in -2i32..=2 {
        for dx in -2i32..=2 {
            if dx * dx + dz * dz <= 4 {
                want.push((10 + dx) as u32 + DIMS.0 * (20 + dz) as u32);
            }
        }
    }
    want.sort_unstable();
    assert_eq!(f.fade_held_columns(), want, "the leaving stand's disc columns, while it fades");

    // Its fade ends at 1.2: the build after one that ran past it lets the columns go.
    frame(&gpu, &mut f, 1.25);
    frame(&gpu, &mut f, 1.3);
    assert!(f.fade_held_columns().is_empty(), "held after the fade: {:?}", f.fade_held_columns());
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn a_dense_revision_that_staged_through_a_whole_fade_publishes_the_shade_a_direct_one_has() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let make = |budget: usize| {
        let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
        f.set_timing(timing());
        f.set_revision_budget(budget);
        f
    };
    // `staged` takes the dense edit one stand a frame; `direct` takes it whole at once.
    let (mut staged, mut direct) = (make(1), make(64));
    let first: Vec<GpuInstance> = (0..4).map(|i| stand(1 + i, shape, 8 + 12 * i, 20)).collect();
    for f in [&mut staged, &mut direct] {
        f.upsert(&first);
        frame(&gpu, f, 0.0);
        frame(&gpu, f, 0.05);
    }
    // Stand 2 leaves at 0.95 (a small edit, taken at once by both): the front's shade eases
    // out over the next frames, so its canopy is built on each (the clock a staging batch
    // resolves its changed columns at moves on with it).
    for f in [&mut staged, &mut direct] {
        f.leave(&[2], 0.95);
        frame(&gpu, f, 0.95);
    }
    // At 1.0 a dense edit: stand 1 leaves from 0.95 (its shade gone by 1.15, while the
    // revision still stages) and three stands arrive.
    let mut clock = 1.0;
    let arriving: Vec<GpuInstance> = (0..3).map(|i| stand(10 + i, shape, 10 + 14 * i, 45)).collect();
    for f in [&mut staged, &mut direct] {
        f.leave(&[1], 0.95);
        f.upsert(&arriving);
    }
    let mut frames = 0;
    loop {
        frame(&gpu, &mut staged, clock);
        frame(&gpu, &mut direct, clock);
        frames += 1;
        if frames > 1 && !staged.staging_revision() {
            break;
        }
        assert!(frames < 40, "the dense revision never published");
        clock += 0.1;
    }
    assert!(frames >= 3 && clock > 1.25, "fixture: the revision staged past the fade ({frames} frames, to {clock})");
    for _ in 0..2 {
        clock += 0.05;
        frame(&gpu, &mut staged, clock);
        frame(&gpu, &mut direct, clock);
    }
    assert_eq!(staged.records.iter().filter(|r| r.alive()).count(), 7, "fixture: the leaving stand is still drawn");
    assert!(staged.read_canopy(&gpu).unwrap() == direct.read_canopy(&gpu).unwrap(),
        "the published canopy differs from the one that never staged");
    assert!(gpu.take_errors().is_empty());
}

#[path = "plant_stall_independent.rs"]
mod independent;

#[path = "free_thread_independent.rs"]
mod free_thread;
