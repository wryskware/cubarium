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
            // allocated, both on the fake device and in CPU memory.
            assert_eq!(core.meshes.len(), core.copies.len());
            assert_eq!(meshes.iter().filter(|m: &&Weak<_>| m.strong_count() > 0).count(), core.copies.len());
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
