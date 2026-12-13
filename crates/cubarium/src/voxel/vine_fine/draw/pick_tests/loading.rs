//! Start without any meshes or estimates. Answer one real request between
//! pictures so that loading order is controlled without running a worker.
use super::*;

const NEAR: Cell = [12, 0, 3];
const FAR: Cell = [12, 0, 5];

fn settle(cap: u32, far_first: bool) -> Core {
    let c = world(256, 16, 256, Topology::Torus);
    let source = Arc::new(source_of(&c, [NEAR, FAR], 1));
    let size = (320, 320);
    let view = from_eye([100., 4., 0.], 0., 0., 90., size, 80.);
    let limits = Some((cap, BIG.1));
    let (report, done) = channel();
    let worker = Worker { work: Arc::default(), done };
    let work = worker.work.clone();
    let mut p = Presenter { worker: Some(worker), threads: 1, ..Default::default() };
    let mut core = Core::default();
    let mut answers = Vec::new();
    let mut meshes = Vec::new();

    // Six distinct meshes. Allow several passes to learn costs and reload
    // winners that were released while the other brick was still loading.
    for frame in 0..24 {
        let out = p.frame(Some(&source), &view, size, PINNED, f64::from(frame) / 60., limits, |f, budget| {
            assert!(budget >= f.len() * 8);
            core.meshes.insert(Arc::as_ptr(f) as usize, f.clone());
            (true, f.len() * 8)
        });
        core.apply(out);
        assert_eq!(p.counts.detail, 2);
        // One lap and only eye-facing quads. Read the actual draws after
        // releases, independently of the presenter's running totals.
        let drawn: usize = core.copies.values().map(|s| core.meshes[&s.2[0]].len()).sum();
        assert!(drawn <= cap as usize);
        assert_eq!(p.counts.submitted_quads, drawn as u64);
        let mut q = work.0.lock().unwrap();
        if p.keep(Some(&source), &view, size, PINNED, limits) {
            assert!(!p.pending() && q.pending.is_empty() && q.active.is_empty());
            // Prices can outlive a mesh. Only the drawn meshes are still
            // allocated on the fake device; in CPU memory, those and the
            // spares kept for a copy coming back (VINE-CHURN).
            assert_eq!(core.meshes.len(), core.copies.len());
            assert_eq!(meshes.iter().filter(|m: &&Weak<_>| m.strong_count() > 0).count(), core.copies.len() + p.spare.len());
            return core;
        }
        let job = if far_first { q.pending.pop_back() } else { q.pending.pop_front() };
        if let Some((key, _, generation)) = job {
            assert!(q.active.insert(key));
            answers.push((key.0[2], key.2));
            let n = [4, 2, 1][usize::from(key.2)];
            let faces = Arc::new(vec![[0; 2]; n]);
            meshes.push(Arc::downgrade(&faces));
            report.send((key, faces, Vec::new(), generation)).unwrap();
        }
    }
    panic!("still loading with cap {cap}, far_first={far_first}, answered (brick z, level) {answers:?}");
}

#[test]
fn a_still_view_keeps_both_patches_when_the_coarse_cost_is_learned_late() {
    // The nearest at four leaves no room for the far patch's one.
    // Each can have two, even after discarding the one-quad mesh.
    for far_first in [false, true] {
        let core = settle(4, far_first);
        for brick in [NEAR, FAR] {
            let shown = &core.copies[&brick.map(|v| v * SIDE)];
            assert_eq!(core.meshes[&shown.2[0]].len(), 2);
        }
    }
}

#[test]
fn a_still_view_stops_loading_when_even_both_coarse_patches_cannot_fit() {
    let core = settle(1, true);
    assert_eq!(core.copies.len(), 1);
    assert!(core.copies.contains_key(&NEAR.map(|v| v * SIDE)));
}

#[test]
fn dense_wall_keeps_affordable_detail_in_camera_order() {
    let c = world(512, 16, 512, Topology::Torus);
    let wall = || grid([28, 6], 8, 1);
    let size = (320, 320);
    // Turn slightly. The row depth gap exceeds the change across the row
    // (8 cos 3° > 56 sin 3°) and every patch has a distinct projected size.
    // Looking square on gives last-bit differences in otherwise equal spans.
    let view = from_eye([260., 4., 0.], 3., 0., 90., size, 160.);
    // Alternating thin and thick patches. All 64 at coarse cost 32 * (1 + 3).
    // The remaining 146 buy three whole rows at +6, then a single +2 upgrade
    // in the next row at its closest end along the view axis (x = 28).
    let coarse = |x: i32| if x % 2 == 0 { 1usize } else { 3 };
    let limits = Some((274, BIG.1));

    for staggered in [false, true] {
        let mut source = Arc::new(source_of(&c, wall(), 1));
        let (report, done) = channel();
        let worker = Worker { work: Arc::default(), done };
        let work = worker.work.clone();
        let mut p = Presenter { worker: Some(worker), threads: 1, ..Default::default() };
        let mut core = Core::default();
        let mut bakes = 0;
        let mut distinct = BTreeSet::new();
        let idle = || {
            let q = work.0.lock().unwrap();
            q.pending.is_empty() && q.active.is_empty()
        };

        // Even answering one job per frame allows a pass over all 192 meshes
        // plus retries. Compare work counts without prescribing a schedule.
        for frame in 1..=256 {
            let now = f64::from(frame) / 60.;
            let out = p.frame(Some(&source), &view, size, PINNED, now, limits, |f, budget| {
                assert_eq!(f[0][1], 0, "uploaded an obsolete reply");
                if budget < f.len() * 8 { return (false, 0); }
                core.meshes.insert(Arc::as_ptr(f) as usize, f.clone());
                (true, f.len() * 8)
            });
            core.apply(out);
            // Only -z faces, one lap, no fades. Measure the draws left on the
            // device, including anything the presenter forgot to take away.
            let drawn: usize = core.copies.values().map(|s| core.meshes[&s.2[0]].len()).sum();
            assert!(drawn <= 274, "frame {frame}, staggered={staggered}: drew {drawn}");
            assert_eq!(p.counts.submitted_quads, drawn as u64);

            if p.keep(Some(&source), &view, size, PINNED, limits) {
                eprintln!("dense wall staggered={staggered}: {bakes} bakes ({} distinct) in {frame} frames", distinct.len());
                assert!(!p.pending() && idle());
                assert_eq!(core.copies.len(), 64);
                for b @ [x, _, z] in wall() {
                    let copy = &core.copies[&b.map(|v| v * SIDE)];
                    let extra = if z < 9 { 6 } else if b == [28, 0, 9] { 2 } else { 0 };
                    assert_eq!(core.meshes[&copy.2[0]].len(), coarse(x) + extra, "brick {b:?}, staggered={staggered}");
                }
                // Force another admission opportunity on the same picture.
                let out = p.frame(Some(&source), &view, size, PINNED, now + 1., limits, |_, _| unreachable!());
                assert!(out.changes.is_empty() && out.released.is_empty());
                assert!(p.keep(Some(&source), &view, size, PINNED, limits));
                assert!(!p.pending() && idle());
                break;
            }
            assert!(frame < 256, "still loading, staggered={staggered}, {bakes} bakes, {} waiting", p.counts.waiting);

            let mut q = work.0.lock().unwrap();
            let partial = staggered && frame % 2 == 1;
            let count = if partial { q.pending.len().min(5) } else { q.pending.len() };
            for _ in 0..count {
                let job = if partial { q.pending.pop_back() } else { q.pending.pop_front() };
                let (key, _, generation) = job.unwrap();
                assert!(q.active.insert(key));
                // Edit one in-flight patch before its reply lands. Mark its old
                // geometry so even a transient stale upload would be caught.
                let stale = staggered && bakes == 0;
                if stale { source = Arc::new(publish(&source, &[(key.0, true)], 2)); }
                let n = coarse(key.0[0]) + [6, 2, 0][usize::from(key.2)];
                let faces = Arc::new(vec![[0, u32::from(stale)]; n]);
                report.send((key, faces, vec![], generation)).unwrap();
                bakes += 1;
                distinct.insert(key);
            }
        }
    }
}
