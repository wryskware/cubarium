//! APP-STALL-TESTS: independent checks of the shared (copy-on-write) plant ranges, the row
//! users handed to a dense revision's back copy, and the emitter table's sorted gather.
//!
//! A child of `life_local_independent` (its fixtures, frame and snapshot). The contract (STEP3
//! package D, kept by APP-STALL): a dense edit is one frozen revision staged in batches; the
//! last complete revision keeps drawing, whole, until it publishes; inputs made meanwhile
//! land after; a full rebuild on install or resync. Three oracles, none of them the staged
//! path: a twin feed fed the same calls whose revision budget never stages (one expansion), a
//! cold feed installed from the final records, and, for the emitter table's crown edges, a
//! plain CPU gather of which settled crown cells face a changing crown cell of their key.
//! Skips without a GPU.
use super::*;

/// The staged feed's batch: small, so a few dozen changed stands take many frames.
const BUDGET: usize = 4;

/// 96 settled 5 × 5 bushes of one style on a 5-cell grid (x 5i + 2, z 5j): their crowns (y 4)
/// tile x 0..=59 whole (two crowns meet at the ring's seam, inside the partial last brick) and
/// z 42..=43, 0..=37 (across the torus seam),
/// so no two stands overlap and every brick at y 0..8 holds more than 64 cells (two chunks).
/// `extras`: some stands carry a canopy disc and an emissive accent.
fn grid(lib: &Lib, extras: bool) -> BTreeMap<u32, GpuInstance> {
    let mut out = BTreeMap::new();
    for j in 0..8u32 {
        for i in 0..12u32 {
            let slot = j * 12 + i;
            let mut r = stand(slot, 0x5000 + u64::from(slot), lib.bush5, (5 * i + 2, 2, 5 * j), 0, 1);
            r.bits |= BIT_SETTLED;
            if extras && slot % 3 == 0 {
                r.discs[0] = pack_disc(4, 400, 2, 4);
            }
            if extras && slot % 5 == 0 {
                r.emit = 1 << 8;
            }
            out.insert(slot, r);
        }
    }
    out
}

/// `r` arriving from nothing at `t0`.
fn arriving(lib: &Lib, mut r: GpuInstance, t0: f32) -> GpuInstance {
    r.prev_shape = lib.empty;
    r.bits &= !BIT_SETTLED;
    r.t0 = t0;
    r
}

fn records(model: &BTreeMap<u32, GpuInstance>) -> Vec<GpuInstance> {
    model.values().copied().collect()
}

/// A feed whose dense edits stage in batches of `BUDGET`, and its twin, which expands any edit
/// whole.
fn pair(gpu: &Gpu, lib: &Lib, salts: &[u32]) -> (LifeFeed, LifeFeed) {
    let mut staged = new_feed(gpu, lib, salts);
    staged.set_revision_budget(BUDGET);
    let mut whole = new_feed(gpu, lib, salts);
    whole.set_revision_budget(1 << 20);
    (staged, whole)
}

/// The same call on both feeds.
fn both(staged: &mut LifeFeed, whole: &mut LifeFeed, f: impl Fn(&mut LifeFeed)) {
    f(staged);
    f(whole);
}

/// A dense edit of the grid: 12 reshapes, 8 removals, 10 births (arriving, overlapping the
/// first grid row across z 42), 4 canopy discs moved: 34 changed stands. Applied to `model`.
fn dense_edit(lib: &Lib, model: &mut BTreeMap<u32, GpuInstance>, clock: f32) -> (Vec<GpuInstance>, Vec<u32>) {
    let mut put = Vec::new();
    for s in (0..96).step_by(8) {
        let r = GpuInstance { shape: lib.bush, prev_shape: lib.bush, ..model[&s] };
        put.push(r);
    }
    for (k, s) in (96..106u32).enumerate() {
        let k = k as u32;
        put.push(arriving(lib, stand(s, 0x9000 + u64::from(s), lib.bush, (5 * k, 2, 40), 0, 1), clock));
    }
    for s in [1, 6, 10, 20] {
        let mut r = model[&s];
        r.discs[0] = if r.discs[0] == [0, 0] { pack_disc(4, 700, 3, 4) } else { [0, 0] };
        put.push(r);
    }
    let removed: Vec<u32> = vec![3, 15, 27, 39, 51, 63, 75, 87];
    for r in &put {
        model.insert(r.slot, *r);
    }
    for s in &removed {
        model.remove(s);
    }
    (put, removed)
}

/// Frames at `clock` until `staged` publishes a revision after `r0`: each staging frame its
/// whole snapshot must equal `front` (the last complete revision, as drawn before the freeze);
/// `during(frame_no, staged, whole)` runs after each staging frame. Returns the publishing
/// frame's snapshots (staged, twin) and its number.
fn stage_out(
    gpu: &Gpu,
    staged: &mut LifeFeed,
    whole: &mut LifeFeed,
    clock: f32,
    r0: u64,
    front: &Snap,
    what: &str,
    mut during: impl FnMut(usize, &mut LifeFeed, &mut LifeFeed),
) -> (Snap, Snap, usize) {
    for frame_no in 1..=40 {
        let s = frame(gpu, staged, clock, None, None);
        let w = frame(gpu, whole, clock, None, None);
        if u64::from(staged.out().revision) == r0 {
            assert!(staged.staging_revision(), "{what}, frame {frame_no}: no new revision and none staging");
            let d = differences(&s, front);
            assert!(d.is_empty(), "{what}, staging frame {frame_no}: the front changed while the back staged:\n  {}", d.join("\n  "));
            during(frame_no, staged, whole);
        } else {
            return (s, w, frame_no);
        }
    }
    panic!("{what}: the revision never published in 40 frames");
}

// --- 1 and 2: batches equal one expansion; the front holds meanwhile ---------------------------

/// **A dense revision staged in batches draws as one expansion of the same final records, and
/// the front draws the last complete revision, whole, on every staging frame.** The grid with
/// six stands still arriving (so the front's emitter table has entries), discs (a canopy) and
/// emissive accents (glow); then 34 stands change at once with a budget of 4 a batch. Every
/// staging frame's cells, keys, claim bins (plant bytes, crown edges, emissive bits), resolved
/// colours, canopy, glow, emitter table, slot planes and draw count equal the frame drawn
/// before the freeze, and the picks still name the removed stands. The published revision
/// equals the twin that expanded the edit whole, and a cold install of the final records.
/// Guards the shared stands, pages and canopy layers: a back write that reached a shared entry
/// or a buffer the front still draws from would show in the front.
#[test]
fn a_dense_revision_in_batches_equals_one_expansion_and_the_front_holds_meanwhile() {
    let Some(gpu) = open() else { return };
    let lib = library();
    let salts = vec![0u32; KEY_COUNT as usize];
    let clock = 3.0;
    let mut model = grid(&lib, true);
    for s in [13, 26, 41, 57, 70, 83] {
        let r = arriving(&lib, model[&s], clock - 0.2);
        model.insert(s, r);
    }
    let (mut staged, mut whole) = pair(&gpu, &lib, &salts);
    let all = records(&model);
    both(&mut staged, &mut whole, |f| f.upsert(&all));
    let front = frame(&gpu, &mut staged, clock, None, None);
    let w = frame(&gpu, &mut whole, clock, None, None);
    assert_same(&front, &w, "the install");
    assert!(!front.emit.is_empty(), "fixture: the front's emitter table has entries");
    assert!(front.canopy.iter().any(|&c| c != 0), "fixture: the front has a canopy");
    let r0 = u64::from(staged.out().revision);

    let (put, removed) = dense_edit(&lib, &mut model, clock);
    let changed = put.len() + removed.len();
    both(&mut staged, &mut whole, |f| {
        f.upsert(&put);
        f.remove(&removed);
    });
    let (s, w, published_at) = stage_out(&gpu, &mut staged, &mut whole, clock, r0, &front, "the dense edit", |n, staged, _| {
        assert_eq!(staged.out().picks.stand(3), Some(0x5003), "staging frame {n}: the picks are the last revision's");
    });
    assert!(published_at >= changed.div_ceil(BUDGET), "published at frame {published_at}: a batch held more than {BUDGET} of {changed} stands");
    assert_eq!(u64::from(staged.out().revision), r0 + 1, "one revision for the whole edit");
    assert_same(&s, &w, "the staged revision against the twin's one expansion");
    assert_same(&s, &cold(&gpu, &lib, &salts, &records(&model), clock, None), "the staged revision against a cold install");
}

// --- 3: a colour change while staging reaches every user of its rows --------------------------

fn lit(key: u32) -> VoxelStyle {
    let mut st = row(key, 1);
    st.emit = [0.9, 0.3, 0.6, 0.0];
    st
}

fn dark(key: u32) -> VoxelStyle {
    let mut st = row(key, 2);
    st.emit = [0.0; 4];
    st
}

/// The row keys the drawn cells use.
fn keys_in_use(f: &LifeFeed, gpu: &Gpu) -> BTreeSet<u32> {
    let read = f.read(gpu).unwrap();
    let n = *read.offsets.last().unwrap() as usize;
    read.keys[..n].iter().copied().collect()
}

/// **A colour change made while a dense revision stages reaches the back, and after publish
/// every user of the changed rows shows it.** The grid (no emissive rows), then 34 stands
/// change with a budget of 4; on the second staging frame every key in use turns emissive (a
/// change of the bins' appearance, so each row's users re-bin): the 62 stands the revision
/// does not touch among them. The front shows nothing of it while the back stages. After the
/// revision publishes and the queued change replays, the feed equals the twin that applied the
/// change at once; a second change after publish (the rows dark again) reaches every user
/// too, and the result equals a cold install with those rows. Guards the row users moved at
/// the freeze: a user lost in the move, or left on the front, keeps its old bins.
#[test]
fn a_colour_change_while_staging_reaches_every_user_of_its_rows() {
    let Some(gpu) = open() else { return };
    let lib = library();
    let salts = vec![0u32; KEY_COUNT as usize];
    let clock = 3.0;
    let mut model = grid(&lib, false);
    let (mut staged, mut whole) = pair(&gpu, &lib, &salts);
    // Start dark: no row emits.
    let start: Vec<(u32, VoxelStyle)> = (0..KEY_COUNT).map(|k| (k, dark(k))).collect();
    both(&mut staged, &mut whole, |f| f.colour_rows(&start));
    let all = records(&model);
    both(&mut staged, &mut whole, |f| f.upsert(&all));
    let front = frame(&gpu, &mut staged, clock, None, None);
    assert_same(&front, &frame(&gpu, &mut whole, clock, None, None), "the install");
    let keys = keys_in_use(&staged, &gpu);
    let r0 = u64::from(staged.out().revision);

    let (put, removed) = dense_edit(&lib, &mut model, clock);
    both(&mut staged, &mut whole, |f| {
        f.upsert(&put);
        f.remove(&removed);
    });
    let lit_rows: Vec<(u32, VoxelStyle)> = keys.iter().map(|&k| (k, lit(k))).collect();
    let mut sent = false;
    let (_, _, published_at) = stage_out(&gpu, &mut staged, &mut whole, clock, r0, &front, "the dense edit", |n, staged, whole| {
        if n == 2 {
            both(staged, whole, |f| f.colour_rows(&lit_rows));
            sent = true;
        }
    });
    assert!(sent, "fixture: the colour change came while the revision staged (published at frame {published_at})");
    // The queued change replays at the next frame.
    let s = frame(&gpu, &mut staged, clock, None, None);
    let w = frame(&gpu, &mut whole, clock, None, None);
    assert!(s.glow.iter().any(|&g| g != 0), "fixture: the lit rows glow");
    assert_same(&s, &w, "the colour change made while staging, after publish");

    // A second change, after publish: the new front holds every row's users.
    let dark_rows: Vec<(u32, VoxelStyle)> = keys.iter().map(|&k| (k, dark(k))).collect();
    both(&mut staged, &mut whole, |f| f.colour_rows(&dark_rows));
    let s = frame(&gpu, &mut staged, clock, None, None);
    let w = frame(&gpu, &mut whole, clock, None, None);
    assert_same(&s, &w, "a colour change after publish");
    let mut fresh = new_feed(&gpu, &lib, &salts);
    fresh.colour_rows(&start);
    fresh.colour_rows(&lit_rows);
    fresh.colour_rows(&dark_rows);
    fresh.upsert(&records(&model));
    assert_same(&s, &frame(&gpu, &mut fresh, clock, None, None), "the recoloured revision against a cold install");
}

// --- 4: the emitter table's crown edges --------------------------------------------------------

/// **The emitter table's crown edges equal an independent gather.** The grid, settled, with
/// ten stands arriving: at the ring's seam (x 0..=4 beside a settled crown at 55..=59), at the
/// torus seam (z 42..=43, 0..=2), side by side (their halos overlap: the same pages
/// gathered twice), and inside crowded bricks (more than 64 cells: two edge chunks). The
/// gather, worked here from the cells read back: a settled crown cell's left (right) edge
/// entry is nonzero exactly when the voxel at x − 1 (x + 1, across the seam) holds a changing
/// cell of its key. Guards the halo pages gathered into a sorted, deduplicated list: a page
/// lost from it drops the edges of the crowns beside its changing cells.
#[test]
fn the_emitter_tables_crown_edges_equal_an_independent_gather() {
    let Some(gpu) = open() else { return };
    let lib = library();
    let salts = vec![0u32; KEY_COUNT as usize];
    let clock = 3.0;
    let mut model = grid(&lib, false);
    // (i, j) on the grid: x 5i + 2, z 5j.
    let changing_at = [(0, 0), (0, 3), (11, 5), (4, 2), (5, 2), (6, 2), (7, 6), (8, 6), (2, 7), (9, 4)];
    let changing: BTreeSet<u32> = changing_at.iter().map(|&(i, j)| j * 12 + i).collect();
    for &s in &changing {
        let r = arriving(&lib, model[&s], clock - 0.1);
        model.insert(s, r);
    }
    let mut f = new_feed(&gpu, &lib, &salts);
    f.upsert(&records(&model));
    let snap = frame(&gpu, &mut f, clock, None, None);
    let read = f.read(&gpu).unwrap();
    let (w, h, _) = DIMS;

    // Every cell's slot, position and key; the changing cells by voxel.
    let mut cells = Vec::new();
    for (slot, win) in read.offsets.windows(2).enumerate() {
        for i in win[0] as usize..win[1] as usize {
            let (at, _, _, leaving, _) = unpack_cell(read.cells[i]);
            assert!(!leaving, "fixture: nothing leaves");
            cells.push((slot as u32, at, read.keys[i]));
        }
    }
    let mut changing_keys: BTreeMap<[u32; 3], BTreeSet<u32>> = BTreeMap::new();
    let mut per_brick: BTreeMap<u32, usize> = BTreeMap::new();
    for &(slot, at, key) in &cells {
        *per_brick.entry(brick_of(w, h, at[0], at[1], at[2])).or_default() += 1;
        if changing.contains(&slot) {
            changing_keys.entry(at).or_default().insert(key);
        }
    }
    let crowded = cells.iter().filter(|(s, at, _)| changing.contains(s) && per_brick[&brick_of(w, h, at[0], at[1], at[2])] > 64).count();
    assert!(crowded > 0, "fixture: changing cells sit in bricks of more than 64 cells");
    let edges: BTreeMap<[u32; 3], u32> = snap
        .emit
        .iter()
        .map(|e| {
            let c = e[0] - 1;
            ([c % w, (c / w) % h, c / (w * h)], e[3])
        })
        .collect();

    let faces = |at: [u32; 3], dx: u32, key: u32| {
        let n = [(at[0] + dx) % w, at[1], at[2]];
        changing_keys.get(&n).is_some_and(|k| k.contains(&key))
    };
    let mut wrong = Vec::new();
    let mut expected = 0;
    let mut seam = false;
    for &(slot, at, key) in &cells {
        // Settled crown cells only (the crowns are at y 4; trunk keys are never a crown's).
        if changing.contains(&slot) || at[1] != 4 {
            continue;
        }
        let word = edges.get(&at).copied().unwrap_or(0);
        let (left, right) = (word & 0xFF != 0, (word >> 8) & 0xFF != 0);
        let (want_left, want_right) = (faces(at, w - 1, key), faces(at, 1, key));
        expected += usize::from(want_left) + usize::from(want_right);
        seam |= at[0] == 59 && want_right;
        if (left, right) != (want_left, want_right) {
            wrong.push(format!("{at:?} (slot {slot}): edges left/right {left}/{right}, want {want_left}/{want_right}"));
        }
    }
    assert!(seam, "fixture: a settled crown at x 59 faces a changing one across the seam");
    assert!(expected >= 20, "fixture: {expected} crown edges face a changing crown");
    assert!(wrong.is_empty(), "{} of the settled crown cells' edges differ from the gather:\n  {}", wrong.len(), wrong.join("\n  "));
}

// --- 5: back-to-back revisions, then an install and a resync ---------------------------------

/// **Two dense revisions back to back, then a rebuild, leave no stale shared entry.** The
/// grid; a dense edit stages; a second dense edit made while it stages (re-editing eight of
/// the first edit's stands, removing four of them, reusing two removed slots for new stands)
/// queues and stages as the next revision once the first publishes; while that one stages, a
/// new shape is installed (the library grows) and a stand takes it, and a resync forces a whole
/// rebuild (the bend exponent away and back). Each published revision equals a cold install of
/// its records; after the rebuild the feed equals a cold install and the twin.
#[test]
fn back_to_back_revisions_and_a_rebuild_leave_no_stale_shared_entry() {
    let Some(gpu) = open() else { return };
    let lib = library();
    let salts = vec![0u32; KEY_COUNT as usize];
    let clock = 3.0;
    let mut model = grid(&lib, true);
    let (mut staged, mut whole) = pair(&gpu, &lib, &salts);
    let all = records(&model);
    both(&mut staged, &mut whole, |f| f.upsert(&all));
    let front = frame(&gpu, &mut staged, clock, None, None);
    frame(&gpu, &mut whole, clock, None, None);
    let r0 = u64::from(staged.out().revision);

    let (put, removed) = dense_edit(&lib, &mut model, clock);
    both(&mut staged, &mut whole, |f| {
        f.upsert(&put);
        f.remove(&removed);
    });
    let first = model.clone();
    // The second edit: back to bush5 for eight reshaped stands, four of the births removed,
    // two removed slots reused, and twenty more stands moved by one cell in x.
    let mut put2 = Vec::new();
    for s in (0..64).step_by(8) {
        put2.push(GpuInstance { shape: lib.bush5, prev_shape: lib.bush5, ..model[&s] });
    }
    for s in [3u32, 15] {
        put2.push(stand(s, 0xA000 + u64::from(s), lib.tree, (5 * (s % 12) + 1, 2, 5 * (s / 12) + 1), 1, 2));
    }
    for s in (2..96).step_by(5).filter(|s| model.contains_key(s) && s % 8 != 0).take(20) {
        let mut r = model[&s];
        let (x, y, z) = anchor_of(&r);
        let x = (x + 1) % DIMS.0;
        r.anchor = pack_anchor(x, y, z);
        r.site = x | z << 16;
        put2.push(r);
    }
    let removed2: Vec<u32> = vec![96, 98, 100, 102];
    let mut second = model.clone();
    for r in &put2 {
        second.insert(r.slot, *r);
    }
    for s in &removed2 {
        second.remove(s);
    }
    let mut sent = false;
    let (s, _, _) = stage_out(&gpu, &mut staged, &mut whole, clock, r0, &front, "the first edit", |n, staged, whole| {
        if n == 2 {
            both(staged, whole, |f| {
                f.upsert(&put2);
                f.remove(&removed2);
            });
            sent = true;
        }
    });
    assert!(sent, "fixture: the second edit came while the first staged");
    assert_same(&s, &cold(&gpu, &lib, &salts, &records(&first), clock, None), "the first revision against a cold install");

    // The second revision freezes at the next frame; the front meanwhile is the first.
    let front2 = s;
    let r1 = u64::from(staged.out().revision);
    let mut grown = lib.lib.clone();
    let mut tall = trunk(6);
    crown(&mut tall, 1, 6, 0x10, 2);
    let tall_id = grown.push(&tall, 6, None).unwrap();
    let mut final_model = second.clone();
    let mut retall = final_model[&1];
    retall.shape = tall_id;
    retall.prev_shape = tall_id;
    final_model.insert(1, retall);
    let mut sent = false;
    let (s, _, _) = stage_out(&gpu, &mut staged, &mut whole, clock, r1, &front2, "the second edit", |n, staged, whole| {
        if n == 2 {
            both(staged, whole, |f| {
                f.set_shapes(&gpu, &grown).unwrap();
                f.upsert(&[retall]);
                f.set_bend_exponent(2.0);
                f.set_bend_exponent(1.0);
            });
            sent = true;
        }
    });
    assert!(sent, "fixture: the install and resync came while the second revision staged");
    assert_eq!(u64::from(staged.out().revision), r1 + 1, "the second edit, one revision");
    assert_same(&s, &cold(&gpu, &lib, &salts, &records(&second), clock, None), "the second revision against a cold install");

    // The queued install and resync replay: a whole rebuild.
    let s = frame(&gpu, &mut staged, clock, None, None);
    let w = frame(&gpu, &mut whole, clock, None, None);
    assert!(!staged.staging_revision(), "a rebuild is never staged");
    let mut fresh = LifeFeed::new(&gpu, DIMS, true, &grown).unwrap();
    fresh.set_timing(TIMING);
    fresh.colour_rows(&all_rows(&salts));
    fresh.upsert(&records(&final_model));
    let c = frame(&gpu, &mut fresh, clock, None, None);
    assert_same(&s, &c, "the rebuild after two revisions against a fresh feed");
    assert_same(&s, &w, "the rebuild against the twin");
}
