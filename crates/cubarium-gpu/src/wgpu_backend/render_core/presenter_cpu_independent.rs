//! PRESENTER-CPU-TESTS: independent checks that the presenter's cheaper plant frame draws
//! what it drew before. The change reuses job buffers, staging sources and bind groups
//! between batches and frames, records a batch's dependent kernels in one compute pass, and
//! skips a quiet frame's plant work. Each of those has a typical way to be wrong (a reused
//! buffer read past this batch's end, a kernel reading what a later one writes, a frame
//! skipped that needed work); the oracles here never come from the reusing feed itself:
//! - a **cold** feed on a device of its own (no staging pool, no job buffers, no cached
//!   groups) given the warm feed's live records in one install and drawn once. With every
//!   stand settled, what a frame draws depends only on the records (FRAME-TAILS' `Snap` is
//!   canonical: cells in slot order, bins sorted, planes per slot), not on history;
//! - a **twin** with the same inputs that draws fewer frames (the picture at a clock is a
//!   function of the inputs and the clock, not of how many frames came before);
//! - a fresh [`LifeCull`] for each view, against one reused across views and fronts;
//! - creation counts ([`Gpu::creation_counts`]) for a truly quiet frame: none.
//! A child of FRAME-TAILS' independent tests for its fixtures and `Snap`. Skips without a GPU.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::life_feed::{ALL_CELLS, CULL_LAPS, Culled, LifeCull, LifeDraw};
use crate::wgpu_backend::render_core::CoreCamera;

/// Never stages: every input taken at once.
const DIRECT: usize = 1 << 20;

fn timing() -> LifeTiming {
    LifeTiming { fade_s: 0.5, grow_s: 0.2, jitter: 0.0, colour_fade_s: 0.6 }
}

/// Site `i` of the 60 (6 apart, no two crowns of reach 2 touching).
fn site(i: usize) -> (u32, u32) {
    (XS[i % 10], ZS[i / 10])
}

fn moved(r: &GpuInstance, (x, z): (u32, u32)) -> GpuInstance {
    GpuInstance { anchor: pack_anchor(x, 2, z), site: x | z << 16, ..*r }
}

/// Frames until no revision is owed (a staged feed's whole edit published); bounded.
fn settle(gpu: &Gpu, f: &mut LifeFeed, clock: f32, what: &str) {
    for _ in 0..96 {
        if !f.revisions_owed() {
            return;
        }
        frame(gpu, f, clock, false, false);
    }
    panic!("{what}: the revision never published");
}

/// A cold feed on `cold`'s device given `warm`'s live records among `slots` (and `salt`'s
/// colour rows) in one install, drawn once at `clock`.
fn cold_snap(cold: &Gpu, sh: &Shapes, warm: &LifeFeed, slots: &[u32], salt: u32, clock: f32) -> Snap {
    // The rows given before anything is drawn: nothing to fade from.
    let mut f = LifeFeed::new(cold, W, true, &sh.libs[0]).unwrap();
    f.set_timing(timing());
    f.colour_rows(&rows(salt));
    f.set_revision_budget(DIRECT);
    let live: Vec<GpuInstance> = slots.iter().map(|&s| warm.record(s)).filter(|r| r.alive()).collect();
    assert!(live.iter().all(settled), "fixture: the cold oracle needs settled stands only");
    f.upsert(&live);
    frame(cold, &mut f, clock, false, true).1.unwrap()
}

fn assert_same(what: &str, got: &Snap, want: &Snap) {
    let diff = differences(got, want);
    assert!(diff.is_empty(), "{what}:\n  {}", diff.join("\n  "));
}

// --- 1: reused resources carry no stale data ---------------------------------------------------

/// **A small batch after a large one draws what a cold feed draws from the same records, as
/// do a batch after the plant buffers regrow and a new world on the same device.** Batch A
/// installs 40 stands (40 geometry jobs, 40-entry gather and page lists in the job buffers);
/// batch B, on other stands, writes 4 (two births, a move, a removal), so B's lists sit in
/// buffers still holding A's tail. Then a stand in slot 1500 (past the 1024-slot buffers:
/// every per-slot buffer is made again, every cached group must follow) with a move; then
/// the feed is dropped and a new one on the same device (its staging pool warm) installs 3
/// stands elsewhere. Both a direct feed and a staged one (revision budget 4, so its edits run
/// as forked batches) are compared after each step with a cold feed of their live records.
/// Guards a job binding left whole (arrayLength reaching A's tail: stands A wrote expanded
/// again into ranges they no longer own, duplicate claimants), a cached group kept over a
/// regrown buffer, and a pooled staging source copied past its own bytes.
#[test]
fn a_small_batch_after_a_large_one_draws_as_a_cold_feed_does_through_regrowth_and_reload() {
    let Some(cold) = gpu() else { return };
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let shapes = [sh.stem, sh.bush, sh.tree];
    let mut feeds = [new_feed(&gpu, &sh, timing(), DIRECT), new_feed(&gpu, &sh, timing(), B)];
    let names = ["direct", "staged"];
    let mut slots: Vec<u32> = (0..40).collect();
    let a: Vec<GpuInstance> = (0..40usize).map(|i| plant(i as u32, i as u64, shapes[i % 3], site(i), i % 3 == 0, i % 5 == 0)).collect();
    for (f, name) in feeds.iter_mut().zip(names) {
        f.upsert(&a);
        frame(&gpu, f, 0.0, false, false);
        settle(&gpu, f, 0.0, name);
        let got = frame(&gpu, f, 0.0, false, true).1.unwrap();
        assert_same(&format!("{name}: after the large batch"), &got, &cold_snap(&cold, &sh, f, &slots, 0, 0.0));
    }

    // B: two births, a move, a removal; none of A's other stands touched.
    let b = [plant(40, 40, sh.bush, site(40), true, true), plant(41, 41, sh.tree, site(41), false, false), moved(&a[3], site(42))];
    slots.extend([40, 41]);
    for (f, name) in feeds.iter_mut().zip(names) {
        let start = f.revision;
        f.upsert(&b);
        f.remove(&[7]);
        frame(&gpu, f, 0.0, false, false);
        if name == "direct" {
            let n = f.last_plant_update().geometry_slots;
            assert!((1..=4).contains(&n), "fixture: the small batch writes at most its 4 stands, not {n}");
        }
        settle(&gpu, f, 0.0, name);
        assert!(f.revision > start, "fixture: {name} published the small batch");
        let got = frame(&gpu, f, 0.0, false, true).1.unwrap();
        assert_same(&format!("{name}: a small batch after the large one"), &got, &cold_snap(&cold, &sh, f, &slots, 0, 0.0));
    }

    // The per-slot buffers regrow: a stand in slot 1500, and a move.
    let far = plant(1500, 1500, sh.bush, site(43), true, false);
    slots.push(1500);
    for (f, name) in feeds.iter_mut().zip(names) {
        f.upsert(&[far, moved(&b[1], site(44))]);
        frame(&gpu, f, 0.0, false, false);
        settle(&gpu, f, 0.0, name);
        let got = frame(&gpu, f, 0.0, false, true).1.unwrap();
        assert_eq!(f.out().picks.stand(1500), Some(far.stand_id()), "{name}: slot 1500 picks its stand");
        assert_same(&format!("{name}: after the slot buffers regrew"), &got, &cold_snap(&cold, &sh, f, &slots, 0, 0.0));
    }

    // A new world on the same device: its staging pool holds the old feeds' sources.
    drop(feeds);
    let mut fresh = new_feed(&gpu, &sh, timing(), DIRECT);
    let world: Vec<GpuInstance> = (50..53usize).map(|i| plant((i - 50) as u32, 900 + i as u64, shapes[i % 3], site(i), true, i == 51)).collect();
    fresh.upsert(&world);
    let got = frame(&gpu, &mut fresh, 0.0, false, true).1.unwrap();
    assert_same("a new world on the warm device", &got, &cold_snap(&cold, &sh, &fresh, &[0, 1, 2], 0, 0.0));
}

// --- 2: one compute pass keeps the kernels' order --------------------------------------------

/// **One batch whose later kernels read what its earlier ones write draws one cell a voxel,
/// the stamp's winner, and ends as a cold feed of the same records draws.** In one edit:
/// stand S leaves its site for an empty one while stand R moves onto S's old cells; a stand
/// dies and another is born on its very cells (same brick, same voxels, a new serial); and a
/// bush is born two voxels along x from a standing one, so their crowns share the column x 10
/// (three voxels). Worked by hand from the shapes (a stem is 1 trunk cell; a bush 2 trunk
/// cells under a 3 x 3 crown; a tree 4 under 3 x 3): every voxel of a live stand shows
/// exactly one cell at full size, nothing else shows, a voxel only one stand reaches shows
/// that stand, and the shared voxels show the newborn bush, the later site by x (the stamp's
/// order, `life_claim_tests`). This oracle does not share the kernels' order: the cold feed
/// runs the same pass, so it guards only history (the staged feed, budget 4, splits the
/// edit across batches). Guards dispatches reordered inside the single pass (a claim resolved
/// on bins not yet reset and gathered, claimants gathered from cells not yet written).
#[test]
fn dependent_kernels_in_one_batch_draw_the_stamps_one_cell_a_voxel() {
    let Some(cold) = gpu() else { return };
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let shapes = [sh.stem, sh.bush, sh.tree];
    let base: Vec<GpuInstance> = (0..20usize).map(|i| plant(i as u32, i as u64, shapes[i % 3], site(i), i % 2 == 0, i % 4 == 0)).collect();
    let (s, r, dead) = (base[4], base[5], base[6]);
    let bush = base[1];
    assert_eq!(bush.shape, sh.bush, "fixture: slot 1 is a bush");
    let edit = [
        moved(&s, site(30)),
        moved(&r, site(4)),
        // Born on the dead stand's cells: the same shape and site, a stand of its own.
        GpuInstance { slot: 20, id: split_id(0x7A11_0000 + 620), ..dead },
        // Two voxels along x from the bush: the crowns (reach 1) share a column.
        GpuInstance { slot: 21, id: split_id(0x7A11_0000 + 621), ..moved(&bush, (site(1).0 + 2, site(1).1)) },
    ];
    for (budget, name) in [(DIRECT, "direct"), (B, "staged")] {
        let mut f = new_feed(&gpu, &sh, timing(), budget);
        f.upsert(&base);
        frame(&gpu, &mut f, 0.0, false, false);
        settle(&gpu, &mut f, 0.0, name);
        f.remove(&[6]);
        f.upsert(&edit);
        frame(&gpu, &mut f, 0.0, false, false);
        if budget == DIRECT {
            assert!(!f.revisions_owed(), "fixture: the direct feed takes the edit at once");
            let n = f.last_plant_update().geometry_slots;
            assert!(n >= 4, "fixture: one batch writes the moved and born stands, not {n}");
        }
        settle(&gpu, &mut f, 0.0, name);
        let got = frame(&gpu, &mut f, 0.0, false, true).1.unwrap();
        let slots: Vec<u32> = (0..22).collect();
        assert!(got.picks[20].is_some() && got.picks[6].is_none(), "fixture: {name}: the birth stands where the death was");
        assert_same(&format!("{name}: the dependent edit"), &got, &cold_snap(&cold, &sh, &f, &slots, 0, 0.0));

        // Each voxel's claimants, by hand from the shapes, and what the feed shows there.
        let mut want: BTreeMap<[u32; 3], Vec<u32>> = BTreeMap::new();
        for slot in 0..22 {
            let r = f.record(slot);
            if !r.alive() {
                continue;
            }
            let (x, z) = (r.site & 0xFFFF, r.site >> 16);
            let (h, crown) = if r.shape == sh.stem { (1, false) } else if r.shape == sh.bush { (2, true) } else { (4, true) };
            assert!(r.shape == sh.stem || r.shape == sh.bush || r.shape == sh.tree, "fixture: known shapes only");
            for dy in 0..h {
                want.entry([x, 2 + dy, z]).or_default().push(slot);
            }
            if crown {
                for dx in [-1i32, 0, 1] {
                    for dz in [-1i32, 0, 1] {
                        want.entry([(x as i32 + dx) as u32, 2 + h, (z as i32 + dz) as u32]).or_default().push(slot);
                    }
                }
            }
        }
        let shared: Vec<[u32; 3]> = want.iter().filter(|(_, v)| v.len() > 1).map(|(k, _)| *k).collect();
        assert_eq!(shared, [[10, 4, 2], [10, 4, 3], [10, 4, 4]], "fixture: only the two bushes' crowns overlap");
        let out = f.read(&gpu).unwrap();
        let mut shown: BTreeMap<[u32; 3], Vec<(u32, f32)>> = BTreeMap::new();
        for c in &out.cells[..*out.offsets.last().unwrap() as usize] {
            let (xyz, slot, _, leaving, time) = crate::plants::unpack_cell(*c);
            let size = crate::plants::cell_scale(100.0, time, leaving, timing().grow_s);
            if size > 0.0 {
                shown.entry(xyz).or_default().push((slot, size));
            }
        }
        let shown_at: BTreeSet<[u32; 3]> = shown.keys().copied().collect();
        let want_at: BTreeSet<[u32; 3]> = want.keys().copied().collect();
        assert_eq!(shown_at, want_at, "{name}: the voxels shown are the live stands' voxels");
        for (xyz, v) in &shown {
            assert!(v.len() == 1 && v[0].1 == 1.0, "{name}: one cell at full size shows at {xyz:?}: {v:?}");
            let rivals = &want[xyz];
            let winner = if rivals.len() == 1 { rivals[0] } else { 21 };
            assert_eq!(v[0].0, winner, "{name}: {xyz:?} (claimed by {rivals:?}) shows the wrong stand");
        }
    }
}

// --- 4: the quiet-frame skip ------------------------------------------------------------------

/// **Frames with nothing new still follow the clock through a leave, a growth and a colour
/// fade; the expiry still lands; and a truly quiet frame makes no buffer or bind group.** A
/// grove of settled stands; at 1.0 one stand (with a disc and an accent) leaves, a stand
/// arrives, and the colour rows change. The feed then draws frames at 1.1, 1.2 and 1.3 with
/// no input (each a candidate for the skip) and is read at 1.35; its twin takes the same
/// leave and birth (same `t0`) only after its 1.0 frame and draws nothing until 1.35. The
/// two must draw the same at 1.35, which the fades move away from what the feed drew at 1.1
/// (checked). At 1.7 every fade has ended: after quiet frames the leaving stand is gone (no
/// pick, no cell) and the picture equals a cold feed's of the live records with the new
/// rows. Before the leave and after it all ends, quiet frames create no buffers or bind
/// groups. Guards a skip keyed to input alone (a frame whose only change is the clock), an
/// expiry left undone because nothing else changed, and per-frame churn left on the quiet
/// path.
#[test]
fn quiet_frames_follow_every_fade_and_expiry_and_create_nothing() {
    let Some(cold) = gpu() else { return };
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let shapes = [sh.stem, sh.bush, sh.tree];
    let grove: Vec<GpuInstance> = (0..12usize).map(|i| plant(i as u32, i as u64, shapes[i % 3], site(i), i % 3 == 0, i % 4 == 0)).collect();
    let mut w = new_feed(&gpu, &sh, timing(), DIRECT);
    let mut t = new_feed(&gpu, &sh, timing(), DIRECT);
    for f in [&mut w, &mut t] {
        f.upsert(&grove);
        frame(&gpu, f, 0.0, true, false);
    }
    // Steady state: each frame's work done before the next is recorded (as with a presenter
    // whose earlier frame has finished), so a staging source a frame used is free again.
    // Without the wait a frame recorded while the GPU is behind may make a source.
    let done = || gpu.wait_off_frame(None, std::time::Duration::from_secs(10)).unwrap();
    let quiet = |w: &mut LifeFeed, clocks: &[f32], what: &str| {
        for &c in &clocks[..2] {
            frame(&gpu, w, c, true, false);
            done();
        }
        let before = gpu.creation_counts();
        for &c in &clocks[2..] {
            frame(&gpu, w, c, true, false);
            done();
            assert_eq!(w.last_plant_update().geometry_slots, 0, "{what}: a quiet frame at {c} planned stands");
        }
        let after = gpu.creation_counts();
        assert_eq!((after.buffers, after.bind_groups), (before.buffers, before.bind_groups), "{what}: quiet frames made buffers or bind groups");
    };
    quiet(&mut w, &[0.1, 0.2, 0.3, 0.4, 0.5], "the settled grove");

    assert!(grove[0].discs[0] != [0; 2] && grove[0].emit != 0, "fixture: the leaving stand casts shade and glows");
    let born = arriving(&sh, plant(20, 20, sh.tree, site(20), true, true), 1.0);
    // The rows change on both feeds' 1.0 frame (a colour fade starts at the frame that takes
    // them). The leave and the birth (both from 1.0) reach the twin only after it, so its
    // next frame, at 1.35, must work them out at 1.35: a feed whose quiet frames did nothing
    // would still show 1.0.
    w.leave(&[0], 1.0);
    w.upsert(&[born]);
    for f in [&mut w, &mut t] {
        f.colour_rows(&rows(1));
        frame(&gpu, f, 1.0, true, false);
    }
    t.leave(&[0], 1.0);
    t.upsert(&[born]);
    let early = frame(&gpu, &mut w, 1.1, true, true).1.unwrap();
    for c in [1.2, 1.3] {
        frame(&gpu, &mut w, c, true, false);
    }
    let got = frame(&gpu, &mut w, 1.35, true, true).1.unwrap();
    let want = frame(&gpu, &mut t, 1.35, true, true).1.unwrap();
    assert!(!differences(&early, &got).is_empty(), "fixture: the fades move the picture between 1.1 and 1.35");
    assert_same("mid-fade, after quiet frames, against the twin that drew none", &got, &want);

    for c in [1.5, 1.6] {
        frame(&gpu, &mut w, c, true, false);
    }
    let end = frame(&gpu, &mut w, 1.7, true, true).1.unwrap();
    assert!(!w.record(0).alive(), "the leaving stand's slot is freed after its window");
    assert_eq!(end.picks[0], None, "nothing picks the gone stand");
    assert!(!end.counts.contains_key(&0), "the gone stand draws no cell");
    let slots: Vec<u32> = (0..21).collect();
    assert_same("every fade ended, against a cold feed", &end, &cold_snap(&cold, &sh, &w, &slots, 1, 1.7));
    quiet(&mut w, &[2.0, 2.1, 2.2, 2.3, 2.4], "after every fade ended");
}

// --- 4: the cull follows the camera ----------------------------------------------------------

/// Each lap's head and draw arguments, and the cells it lists (offsets dropped: a reused cull
/// may have more room).
fn laps_of(gpu: &Gpu, c: &Culled, laps: usize) -> Vec<([u32; 4], Vec<u32>)> {
    let list = read_words(gpu, &c.list, c.list.size()).unwrap();
    let args = read_words(gpu, &c.args, c.args.size()).unwrap();
    (0..laps)
        .map(|j| {
            let head: [u32; 4] = args[4 * j..4 * j + 4].try_into().unwrap();
            let cells = if list[j] == ALL_CELLS { Vec::new() } else { list[list[j] as usize..][..head[1] as usize].to_vec() };
            (head, cells)
        })
        .collect()
}

/// **One cull kept across frames lists, for each camera and front, what a fresh cull lists.**
/// A grove drawn once; the cull reused for a close view, another close view and the same one
/// with two slots hidden; then the grove grows (a new front: new cell buffers) and the reused
/// cull draws the second view again. Each list is checked against a new [`LifeCull`] given
/// the same draw, view and hidden slots, and the two views list different cells (the
/// fixture). Guards cached cull groups bound to an old front, a camera change not reaching a
/// reused cull, and a hidden list kept from the frame before.
#[test]
fn a_reused_cull_follows_the_camera_hidden_slots_and_a_new_front() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let shapes = [sh.stem, sh.bush, sh.tree];
    let mut f = new_feed(&gpu, &sh, timing(), DIRECT);
    let grove: Vec<GpuInstance> = (0..30usize).map(|i| plant(i as u32, i as u64, shapes[i % 3], site(i), false, false)).collect();
    f.upsert(&grove);
    let draw_now = |f: &mut LifeFeed| {
        let mut e = gpu.encoder("cull test draw");
        f.record_expand(&gpu, &mut e, None).unwrap();
        let d = f.record_draw(&gpu, &mut e, 0.0, &wind(0.0), &[1.0; 20]).unwrap();
        gpu.queue.submit([e.finish()]);
        d
    };
    let draw = draw_now(&mut f);
    let size = (96, 64);
    let near = CoreCamera::perspective([15.0, 3.0, 10.0], 20.0, 30.0, 40.0, 10.0).view(size).view_proj;
    let far_side = CoreCamera::perspective([45.0, 3.0, 31.0], 200.0, 30.0, 40.0, 10.0).view(size).view_proj;
    let laps = [[0.0f32; 3], [0.0, 0.0, W.2 as f32]];
    let mut kept = LifeCull::new(&gpu);
    let run = |cull: &mut LifeCull, draw: &LifeDraw, view: [[f32; 4]; 4], hidden: &[u32]| {
        let mut e = gpu.encoder("cull test");
        let hidden: Vec<crate::wgpu_backend::life_feed::HiddenPlant> = hidden.iter().map(|&s| crate::wgpu_backend::life_feed::HiddenPlant::everywhere(s)).collect();
        let c = cull.record(&gpu, &mut e, draw, view, &laps, 0.0, &hidden).unwrap().expect("culled");
        gpu.queue.submit([e.finish()]);
        laps_of(&gpu, &c, laps.len())
    };
    let first = run(&mut kept, &draw, near, &[]);
    assert_eq!(first, run(&mut LifeCull::new(&gpu), &draw, near, &[]), "the first view");
    let second = run(&mut kept, &draw, far_side, &[]);
    assert_ne!(first, second, "fixture: the two views list different cells");
    assert_eq!(second, run(&mut LifeCull::new(&gpu), &draw, far_side, &[]), "the camera moved, nothing else");
    // Two slots the second view lists (a cell's slot: its second word's low 19 bits).
    let cells = read_words(&gpu, &draw.out.cells, draw.out.cells.size()).unwrap();
    let mut seen: Vec<u32> = second[0].1.iter().map(|&i| cells[4 * i as usize + 1] & 0x7FFFF).collect();
    seen.dedup();
    seen.sort_unstable();
    seen.dedup();
    let two = [seen[0], *seen.last().unwrap()];
    let hidden = run(&mut kept, &draw, far_side, &two);
    assert_ne!(hidden, second, "fixture: the hidden slots had listed cells");
    assert_eq!(hidden, run(&mut LifeCull::new(&gpu), &draw, far_side, &two), "two slots hidden");

    // Trees on every site, a layer at a time (overlapping stands claim between them), until
    // the cells outgrow their buffer.
    let mut grown = None;
    for layer in 0..12u32 {
        let base = 30 + 60 * layer;
        let more: Vec<GpuInstance> = (0..60usize).map(|i| plant(base + i as u32, u64::from(base) + i as u64, sh.tree, site(i), false, false)).collect();
        f.upsert(&more);
        let d = draw_now(&mut f);
        if d.out.cells != draw.out.cells {
            grown = Some(d);
            break;
        }
    }
    let grown = grown.expect("fixture: the grove's growth made a new cell buffer");
    let after = run(&mut kept, &grown, far_side, &[]);
    assert_ne!(after, second, "fixture: the grown grove lists more cells");
    assert_eq!(after, run(&mut LifeCull::new(&gpu), &grown, far_side, &[]), "a new front");
    assert!(laps.len() <= CULL_LAPS);
    assert!(gpu.take_errors().is_empty());
}
