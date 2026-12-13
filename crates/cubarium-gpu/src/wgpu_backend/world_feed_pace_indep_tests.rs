//! FEED-PACE-TESTS (the independent pass over FEED-PACE, d6410dd81): **a caller that runs the
//! GPU world's stages only while they are owed still ends with the planes of the lanes.**
//!
//! The contract under test is the owed predicates' (`WorldFeed::scrub_owed`, `compose_owed`,
//! `take_roof_owed`, and `skip_compose` for a frame without a compose), driven the way the
//! presenter's paced frame drives them ([`paced`]): the staged lists scattered, the scrub
//! while a lap is owed, the compose while a brick may be dirty (else skipped), the roof once a
//! material mark is owed. Oracles, written from the rules and not read off the GPU:
//! - the volume: `reference`, the compose tests' §4.2 rule on the CPU (no life, no canopy);
//! - the roof: [`roof_of`], the roof rule restated (voxels up to the nearest solid cell above
//!   in the column, clamped to 255, 0 under open sky);
//! - an end: every owed stage stops within a bound worked out from the budgets.
//!
//! A small compose budget and scrub step make the work span frames, so edits land in the
//! middle of a compose backlog and of a scrub lap.
#![forbid(unsafe_code)]

use super::*;

/// The compose's bricks a frame and the scrub's, here (27 bricks: 7 and 6 frames).
const BUDGET: u32 = 4;
const STEP: u32 = 5;
const DIMS: (u32, u32, u32) = (20, 19, 17);

/// The roof rule over terrain words, restated: in each column, top down, a cell holds the
/// voxels up to the nearest solid cell above it (clamped to 255), 0 with none above.
fn roof_of(terrain: &[u32], (w, h, d): (u32, u32, u32)) -> Vec<u8> {
    let mut out = vec![0; terrain.len()];
    for z in 0..d {
        for x in 0..w {
            let mut above: Option<u32> = None;
            for y in (0..h).rev() {
                let i = ((z * h + y) * w + x) as usize;
                out[i] = above.map_or(0, |a| (a - y).min(255) as u8);
                if terrain[i] & 0xFF != 0 {
                    above = Some(y);
                }
            }
        }
    }
    out
}

/// The GPU world under test, its volume and its roof (`None`: no R8Uint storage here).
struct Paced {
    feed: WorldFeed,
    vol: wgpu::Texture,
    roof: Option<wgpu::Texture>,
    bins: LifeBins,
}

/// What one paced frame ran: (scrub, compose, roof).
type Ran = (bool, bool, bool);

/// **One frame as the presenter paces the GPU world**: staged lists scattered, then each
/// stage only while it is owed.
fn paced(gpu: &Gpu, p: &mut Paced) -> Ran {
    let mut ran = (false, false, false);
    frame(gpu, |e, up| {
        p.feed.record_apply(gpu, e, up).expect("applied");
        if p.feed.scrub_owed() {
            p.feed.record_scrub(gpu, e, up, &p.vol, &p.bins, None, STEP).expect("scrubbed");
            ran.0 = true;
        }
        if p.feed.compose_owed() {
            p.feed.record_compose(gpu, e, up, &p.vol, &p.bins, None, BUDGET).expect("composed");
            ran.1 = true;
        } else {
            p.feed.skip_compose(e);
        }
        if let Some(roof) = &p.roof
            && p.feed.take_roof_owed()
        {
            p.feed.record_roof(gpu, e, up, roof, false).expect("roof");
            ran.2 = true;
        }
    });
    ran
}

/// The most paced frames the owed work may take once nothing more is staged: a whole scrub
/// lap, then the compose of every brick at the budget, twice over.
fn settle_bound(bricks: u32) -> u32 {
    2 * (bricks.div_ceil(STEP) + bricks.div_ceil(BUDGET)) + 4
}

/// Paced frames until no stage is owed; panics past [`settle_bound`]. Returns the frames.
fn settle(gpu: &Gpu, p: &mut Paced, what: &str) -> u32 {
    let bound = settle_bound(p.feed.bricks());
    let mut frames = 0;
    while p.feed.scrub_owed() || p.feed.compose_owed() {
        paced(gpu, p);
        frames += 1;
        assert!(frames <= bound, "{what}: the stages still owe work after {frames} frames (bound {bound})");
    }
    frames
}

fn new_paced(gpu: &Gpu, world: &World) -> Paced {
    let feed = loaded(gpu, world, false);
    let vol = volume(gpu, world.dims);
    sentinel(gpu, &vol, world.dims);
    let roof = roof_storage_ok(gpu).then(|| {
        let (w, h, d) = world.dims;
        let t = gpu.texture(
            "pace test roof",
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
            wgpu::TextureDimension::D3,
            wgpu::TextureFormat::R8Uint,
            ROOF_USAGE | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        );
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &vec![0xEE; (w * h * d) as usize],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
        );
        t
    });
    Paced { feed, vol, roof, bins: LifeBins::empty(gpu, world.dims) }
}

/// The planes are the lanes': the volume by the compose rule, no dirty brick left, and the
/// roof by the roof rule.
fn assert_planes(gpu: &Gpu, p: &Paced, world: &World, what: &str) {
    let got = p.feed.read_volume(gpu, &p.vol).unwrap();
    let want = reference(world, false);
    let bad: Vec<usize> = (0..want.len()).filter(|&i| got[i] != want[i]).collect();
    assert!(bad.is_empty(), "{what}: {} texels unlike the lanes, first {:?}: got {:?}, want {:?}",
        bad.len(), bad.first(), bad.first().map(|&i| got[i]), bad.first().map(|&i| want[i]));
    let dirty: u32 = p.feed.read_dirty(gpu).unwrap()[..p.feed.dirty_words() as usize].iter().map(|w| w.count_ones()).sum();
    assert_eq!(dirty, 0, "{what}: {dirty} bricks left dirty");
    if let Some(roof) = &p.roof {
        let got = p.feed.read_roof(gpu, roof).unwrap();
        let want = roof_of(&world.terrain, world.dims);
        let bad = got.iter().zip(&want).filter(|(a, b)| a != b).count();
        assert_eq!(bad, 0, "{what}: {bad} roof texels unlike the roof rule over the lanes");
    }
}

/// Seeded lists over `n` distinct cells: each cell gets some of a material, water and pore
/// byte and a mark word (`kinds`: bit 0 material, 1 water, 2 pore, 3 marks), applied to
/// `world` as the GPU will apply them.
fn edits(world: &mut World, salt: u32, n: u32, kinds: u32) -> (LaneLists, MarkList) {
    let (w, h, d) = world.dims;
    let cells: std::collections::BTreeSet<u32> = (0..n).map(|k| mix(k.wrapping_mul(31).wrapping_add(salt)) % (w * h * d)).collect();
    let (mut lanes, mut marks) = (LaneLists::default(), MarkList::default());
    for c in cells {
        let r = mix(c ^ salt.wrapping_mul(0x9E37));
        let t = &mut world.terrain[c as usize];
        if kinds & 1 != 0 {
            let m = if r % 3 == 0 { 0 } else { (1 + r % 8) as u8 };
            lanes.material.cells.push(c);
            lanes.material.vals.push(m);
            *t = *t & !0xFF | u32::from(m);
        }
        if kinds & 2 != 0 {
            let v = (r >> 8) as u8;
            lanes.water.cells.push(c);
            lanes.water.vals.push(v);
            *t = *t & !0xFF00 | u32::from(v) << 8;
        }
        if kinds & 4 != 0 {
            let v = (r >> 16) as u8;
            lanes.pore.cells.push(c);
            lanes.pore.vals.push(v);
            *t = *t & !0xFF_0000 | u32::from(v) << 16;
        }
        if kinds & 8 != 0 {
            let word = if r >> 30 == 0 { 0 } else { PRESENT | mix(r) & 0x00FF_FF3F };
            marks.cells.push(c);
            marks.words.push(word);
            world.marks[c as usize] = word;
        }
    }
    (lanes, marks)
}

/// FEED-PACE-TESTS: **paced frames end with the planes of the lanes, whatever the edits.** A
/// loaded world (every brick owed), then 16 seeded steps: a few records or many (more bricks
/// than one compose budget), material, water, pore or marks alone or together, two versions
/// staged before one frame, and whole terrain slices; each step followed by 1 to 3 paced
/// frames, so edits land mid-backlog and mid-lap. Once nothing is staged the owed stages stop
/// within a lap and the compose of every brick, the volume is the compose rule over the final
/// lanes (no dirty brick left) and the roof is the roof rule over them; further frames run no
/// stage. Rejects a gate that forgets a scatter's or a whole slice's bricks, pays the compose
/// off faster than it works, never stops owing, takes the roof's mark without its pass, or
/// owes the roof only for records and not for slices.
#[test]
fn paced_frames_end_with_the_planes_of_the_lanes_after_any_edits() {
    let Some(gpu) = device() else { return };
    let mut world = scene(DIMS, 41);
    world.life.clear();
    let mut p = new_paced(&gpu, &world);
    let bricks = p.feed.bricks();
    assert_eq!(bricks, 27, "fixture: 3 x 3 x 3 bricks");
    let (w, h, _) = DIMS;
    let mut ran_any = (false, false, false);
    for step in 0..16u32 {
        let salt = 1000 + step * 77;
        match step % 6 {
            // A whole terrain slice: z layers 8..16, every cell's word new.
            5 => {
                let first = 8 * w * h;
                let words: Vec<u32> = (0..8 * w * h).map(|i| {
                    let r = mix(i.wrapping_add(salt));
                    terrain_word(if r % 2 == 0 { 0 } else { (1 + r % 8) as u8 }, (r >> 8) as u8, (r >> 16) as u8)
                }).collect();
                world.terrain[first as usize..(first + 8 * w * h) as usize].copy_from_slice(&words);
                frame(&gpu, |e, up| {
                    p.feed.upload_whole(&gpu, e, up, &[WholeSlice::Terrain { first, words: &words }]).expect("whole slice");
                });
            }
            // Two versions staged before one frame.
            4 => {
                let (l, m) = edits(&mut world, salt, 6, 0b0010);
                p.feed.stage(&l, &m).expect("staged");
                let (l, m) = edits(&mut world, salt + 1, 6, 0b1001);
                p.feed.stage(&l, &m).expect("staged");
            }
            k => {
                // Many records (bricks well past one compose budget) or a few.
                let n = if step % 2 == 0 { 120 } else { 3 };
                let kinds = [0b0010, 0b0001, 0b1000, 0b1111][k as usize % 4];
                let (l, m) = edits(&mut world, salt, n, kinds);
                p.feed.stage(&l, &m).expect("staged");
            }
        }
        for _ in 0..1 + mix(salt) % 3 {
            let r = paced(&gpu, &mut p);
            ran_any = (ran_any.0 | r.0, ran_any.1 | r.1, ran_any.2 | r.2);
        }
    }
    assert!(ran_any.0 && ran_any.1, "fixture: the steps ran the scrub and the compose");
    assert!(p.feed.compose_owed() || p.feed.scrub_owed(), "fixture: the steps end with work still owed");
    let frames = settle(&gpu, &mut p, "after the edits");
    eprintln!("pace: settled {frames} frames after the last step (bound {})", settle_bound(bricks));
    assert_planes(&gpu, &p, &world, "settled");
    for k in 0..3 {
        assert_eq!(paced(&gpu, &mut p), (false, false, false), "frame {k} after the settle ran a stage");
    }
}

/// FEED-PACE-TESTS: **a version in the middle of a scrub lap owes a whole lap after it.** A
/// settled world; a water record starts a lap and two frames check 10 of its 27 bricks. Then
/// every texel of the volume goes stale (a stand-in for whatever the scrub is there to catch)
/// in the frame a second version lands. The paced frames after it check a whole lap from that
/// version, so every brick is found and composed again: the volume ends as the lanes'. Rejects
/// a lap that runs on from where it was (it never rechecks the bricks it had passed) and a
/// version that owes no lap at all.
#[test]
fn a_version_in_the_middle_of_a_scrub_lap_owes_a_whole_lap_after_it() {
    let Some(gpu) = device() else { return };
    let mut world = scene(DIMS, 42);
    world.life.clear();
    let mut p = new_paced(&gpu, &world);
    settle(&gpu, &mut p, "the load");
    assert_planes(&gpu, &p, &world, "loaded");
    let (l, m) = edits(&mut world, 7, 1, 0b0010);
    p.feed.stage(&l, &m).expect("staged");
    paced(&gpu, &mut p);
    paced(&gpu, &mut p);
    assert!(p.feed.scrub_owed(), "fixture: the lap is not done after 10 of 27 bricks");
    sentinel(&gpu, &p.vol, DIMS);
    let (l, m) = edits(&mut world, 8, 1, 0b0010);
    p.feed.stage(&l, &m).expect("staged");
    settle(&gpu, &mut p, "after the version mid-lap");
    assert_planes(&gpu, &p, &world, "after the version mid-lap");
}

/// FEED-PACE-TESTS: **a skipped compose reads as a compose that found nothing.** Two feeds over
/// the same world each compose a record's brick; then one skips its compose and the other
/// composes with nothing dirty. The work counters the light resolve and the hierarchy follow
/// (bricks seen, composed, deferred) read the same on both, and both volumes are the lanes'.
/// Rejects a skip that leaves the last compose's bricks to be followed again.
#[test]
fn a_skipped_compose_reads_as_a_compose_that_found_nothing() {
    let Some(gpu) = device() else { return };
    let mut world = scene(DIMS, 43);
    world.life.clear();
    let mut a = new_paced(&gpu, &world);
    let mut b = new_paced(&gpu, &world);
    settle(&gpu, &mut a, "a's load");
    settle(&gpu, &mut b, "b's load");
    let (l, m) = edits(&mut world, 9, 4, 0b1011);
    for p in [&mut a, &mut b] {
        p.feed.stage(&l, &m).expect("staged");
        frame(&gpu, |e, up| {
            p.feed.record_apply(&gpu, e, up).expect("applied");
            p.feed.record_compose(&gpu, e, up, &p.vol, &p.bins, None, COMPOSE_BUDGET).expect("composed");
        });
        let n = p.feed.read_counters(&gpu).unwrap();
        assert!(n.composed > 0, "fixture: the records' bricks were composed");
    }
    assert!(!a.feed.compose_owed(), "a compose of every dirty brick still owes one");
    frame(&gpu, |e, _| a.feed.skip_compose(e));
    frame(&gpu, |e, up| {
        b.feed.record_compose(&gpu, e, up, &b.vol, &b.bins, None, COMPOSE_BUDGET).expect("composed");
    });
    let (na, nb) = (a.feed.read_counters(&gpu).unwrap(), b.feed.read_counters(&gpu).unwrap());
    assert_eq!((nb.seen, nb.composed, nb.deferred), (0, 0, 0), "fixture: a compose with nothing dirty finds nothing");
    assert_eq!((na.seen, na.composed, na.deferred), (nb.seen, nb.composed, nb.deferred), "a skipped compose's counts");
    assert!(!a.feed.composed_live(), "a skipped compose leaves bricks to follow");
    for (p, what) in [(&a, "skipped"), (&b, "composed with nothing dirty")] {
        assert_eq!(p.feed.read_volume(&gpu, &p.vol).unwrap(), reference(&world, false), "{what}: the volume");
    }
}
