//! VINE-CHURN-TESTS: an independent pass over the spares (a mesh no copy draws, kept on the
//! CPU while its brick is unchanged, so a copy coming back takes it again instead of a bake).
//!
//! The requirement is the oracle: a brick is baked when first needed or when it changed; a mesh
//! that leaves the detailed set with its brick unchanged comes back with no new bake; a changed
//! (or removed and added again) brick never shows a mesh of an older revision, whatever the
//! change log tells the presenter; the spares keep to their bound; and the choice of which
//! copies get detail, under the same caps and order, is that of a presenter without spares.
//! A fake bake worker answers every bake asked for between pictures; the core's side (the
//! change lists applied, uploads less releases) is what is checked as drawn.
use super::*;

const A: Cell = [12, 0, 3];
const B: Cell = [12, 0, 5];
const C: Cell = [11, 0, 4];

/// A presenter, its core and a fake bake worker that answers every bake asked for between
/// pictures with `quads(key)` quads of `[level, revision]`, all facing -z (so a copy in front of
/// the eye submits its whole mesh).
struct Rig {
    p: Presenter,
    work: Arc<(Mutex<Queue>, Condvar)>,
    report: std::sync::mpsc::Sender<Answer>,
    core: Core,
    size: (u32, u32),
    limits: (u32, u32),
    frames: u32,
    quads: fn(Key) -> usize,
    /// Every key asked for over the run, and how many keys were asked again.
    ever: BTreeSet<Key>,
    asked_again: u32,
}

/// What one picture did: the keys asked for, copy changes and releases sent to the core, and
/// meshes uploaded.
#[derive(Default)]
struct Did {
    asked: Vec<Key>,
    changes: usize,
    released: usize,
    uploads: usize,
}

fn by_level(k: Key) -> usize {
    [4, 2, 1][usize::from(k.2)]
}

impl Rig {
    fn new(limits: (u32, u32), quads: fn(Key) -> usize) -> Rig {
        let (report, done) = channel();
        let worker = Worker { work: Arc::default(), done };
        let work = worker.work.clone();
        // Two threads: a window of 48 bakes, more than any picture here asks for.
        let p = Presenter { worker: Some(worker), threads: 2, ..Default::default() };
        Rig { p, work, report, core: Core::default(), size: (320, 320), limits, frames: 0, quads,
            ever: BTreeSet::new(), asked_again: 0 }
    }

    /// One picture; the core takes its changes; the bakes it asked for are answered.
    fn picture(&mut self, source: &Arc<Source>, view: &CoreView, what: &str) -> Did {
        let now = f64::from(self.frames) / 60.;
        self.frames += 1;
        let mut did = Did::default();
        let core = &mut self.core;
        let uploads = &mut did.uploads;
        let out = self.p.frame(Some(source), view, self.size, PINNED, now, Some(self.limits), |f, budget| {
            if budget < f.len() * 8 { return (false, 0); }
            core.meshes.insert(Arc::as_ptr(f) as usize, f.clone());
            *uploads += 1;
            (true, f.len() * 8)
        });
        did.changes = out.changes.len();
        did.released = out.released.len();
        self.core.apply(out);
        // One lap, -z faces only: the quads drawn are the meshes' lengths. Never past the cap,
        // and the presenter's own count is the core's.
        let mut drawn = 0;
        for s in self.core.copies.values() {
            for ptr in s.2.into_iter().filter(|&p| p != 0) {
                let mesh = self.core.meshes.get(&ptr).unwrap_or_else(|| panic!("{what}: copy {:?} draws a mesh released or never uploaded", s.0));
                drawn += mesh.len();
            }
        }
        assert!(drawn as u64 <= u64::from(self.limits.0), "{what}: {drawn} quads drawn past the cap {}", self.limits.0);
        assert_eq!(self.p.counts.submitted_quads, drawn as u64, "{what}: the presenter's quads are not the core's");
        let mut q = self.work.0.lock().unwrap();
        while let Some((key, _, generation)) = q.pending.pop_front() {
            assert!(q.active.insert(key));
            let faces = Arc::new(vec![[u32::from(key.2), key.1 as u32]; (self.quads)(key)]);
            self.report.send((key, faces, Vec::new(), generation)).unwrap();
            did.asked.push(key);
            if !self.ever.insert(key) {
                self.asked_again += 1;
            }
        }
        did
    }

    /// Pictures of `view` until the presenter keeps its choice (settled).
    fn settle(&mut self, source: &Arc<Source>, view: &CoreView, what: &str) {
        for i in 0..64 {
            if i > 0 && self.p.keep(Some(source), view, self.size, PINNED, Some(self.limits)) {
                return;
            }
            self.picture(source, view, &format!("{what}, settling picture {i}"));
        }
        panic!("{what}: not settled in 64 pictures");
    }

    /// What the core draws, by content: each copy's origin and its meshes' (quads, level,
    /// revision). Comparable between presenters whose meshes are different allocations.
    fn drawn(&self) -> Vec<(Cell, Vec<(usize, u32, u32)>)> {
        self.core.copies.values().map(|s| (s.0, s.2.into_iter().filter(|&p| p != 0)
            .map(|p| { let m = &self.core.meshes[&p]; (m.len(), m[0][0], m[0][1]) }).collect())).collect()
    }

    /// The brick and its mesh's revision for each copy drawn.
    fn revisions(&self) -> Vec<(Cell, u32)> {
        self.drawn().into_iter().flat_map(|(o, ms)| ms.into_iter().map(move |m| (o.map(|v| v / SIDE), m.2))).collect()
    }
}

/// The spares as a presenter before VINE-CHURN held them: none (each dropped with its prices
/// as the bound drops one).
fn without_spares(p: &mut Presenter) {
    let held: Vec<(Cell, u8)> = p.spare.keys().copied().collect();
    for at in held {
        let s = p.drop_spare(at).expect("a spare");
        p.forget_costs((at.0, s.rev, at.1));
    }
}

/// The spares' book agrees with itself: the bytes counted are the bytes held, the order names
/// each spare once (by its place in it), the frame's counts are the spares', and the bound holds.
fn spares_consistent(p: &Presenter, what: &str) {
    assert_eq!(p.spare_bytes, p.spare.values().map(|s| s.bytes).sum::<usize>(), "{what}: bytes counted");
    assert_eq!(p.spare_order.len(), p.spare.len(), "{what}: order entries");
    for (seq, at) in &p.spare_order {
        assert_eq!(p.spare.get(at).map(|s| s.seq), Some(*seq), "{what}: an order entry names no spare");
    }
    assert_eq!((p.counts.spare_meshes as usize, p.counts.spare_bytes), (p.spare.len(), p.spare_bytes), "{what}: counts");
    assert!(p.spare_bytes <= SPARE_BYTES, "{what}: {} bytes held past the bound", p.spare_bytes);
}

/// Three bricks in view; the eye turns away (every copy leaves) and back. While it is away A is
/// edited twice and C is removed and added again; B is untouched. However the presenter learns of
/// the edits (a picture at every version, versions skipped with the log naming them, or a gap in
/// the log), coming back B draws the very mesh it drew before and asks for no bake, and A and C
/// ask for bakes of their current revisions only and never draw an older one. Rejects spares of
/// a changed or removed brick held on (dropped only when the log is unknown), and an old mesh
/// handed back to a returning copy.
#[test]
fn a_returning_copy_takes_back_only_meshes_of_its_bricks_current_revision() {
    let c = world(256, 16, 256, Topology::Torus);
    let toward = from_eye([100., 4., 0.], 0., 0., 90., (320, 320), 80.);
    let away = from_eye([100., 4., 0.], 180., 0., 90., (320, 320), 80.);
    for mode in ["a picture at every version", "versions skipped, the log naming them", "a gap in the log"] {
        let mut r = Rig::new(BIG, by_level);
        let s0 = Arc::new(source_of(&c, [A, B, C], 1));
        r.settle(&s0, &toward, mode);
        // By origin: C (x 88), then A and B (x 96; z 24, 40).
        assert_eq!(r.revisions(), vec![(C, 1), (A, 1), (B, 1)], "{mode}: all three drawn");
        let b_mesh = r.core.copies[&B.map(|v| v * SIDE)].2;
        r.picture(&s0, &away, mode);
        assert!(r.core.copies.is_empty(), "{mode}: the turned eye still draws a copy");
        assert_eq!(r.p.counts.spare_meshes, 3, "{mode}: the three meshes let go are not all kept");
        spares_consistent(&r.p, mode);

        let keep = if mode == "a gap in the log" { 1 } else { 32 };
        let s1 = Arc::new(publish(&s0, &[(A, true)], keep));
        if mode == "a picture at every version" { r.picture(&s1, &away, mode); }
        let s2 = Arc::new(publish(&s1, &[(A, true), (C, false)], keep));
        if mode == "a picture at every version" { r.picture(&s2, &away, mode); }
        let s3 = Arc::new(publish(&s2, &[(C, true)], keep));
        r.picture(&s3, &away, mode);
        assert_eq!((s3.bricks[&A], s3.bricks[&B], s3.bricks[&C]), (3, 1, 4));
        assert!(r.p.spare.iter().all(|(at, s)| s3.bricks.get(&at.0) == Some(&s.rev)), "{mode}: a spare of an older revision is held");
        assert_eq!((r.p.counts.spare_meshes, r.p.counts.spare_bytes), (1, 4 * 8), "{mode}: B's mesh (4 quads of 8 bytes) alone is kept");
        spares_consistent(&r.p, mode);

        let back = r.picture(&s3, &toward, mode);
        assert_eq!(r.core.copies.get(&B.map(|v| v * SIDE)).map(|s| s.2), Some(b_mesh), "{mode}: B does not draw its own mesh at once");
        assert!(back.asked.iter().all(|k| k.0 != B), "{mode}: B, unchanged, asked for a bake: {:?}", back.asked);
        let mut asked: Vec<(Cell, u64)> = back.asked.iter().map(|k| (k.0, k.1)).collect();
        asked.sort_unstable();
        asked.dedup();
        assert_eq!(asked, vec![(C, 4), (A, 3)], "{mode}: the changed bricks' current revisions asked for");
        for i in 0..8 {
            for (b, rev) in r.revisions() {
                assert_eq!(u64::from(rev), s3.bricks[&b], "{mode}, picture {i} back: brick {b:?} draws revision {rev}");
            }
            if r.p.keep(Some(&s3), &toward, r.size, PINNED, Some(r.limits)) { break; }
            let did = r.picture(&s3, &toward, mode);
            assert!(did.asked.iter().all(|k| k.0 != B), "{mode}: B asked for a bake later");
        }
        assert_eq!(r.revisions(), vec![(C, 4), (A, 3), (B, 1)], "{mode}: settled back, each brick at its revision");
    }
}

/// A camera turning back and forth over a field under a binding quad cap, the world unchanged:
/// at every view, once settled, the copies drawn and their meshes are those of a presenter that
/// keeps no spares (the same caps, order and history); no picture draws past the cap, a mesh
/// taken back included; no key is baked twice (the field's meshes fit the bound many times over),
/// while without spares the same walk bakes again; and a settled view asked again bakes, takes
/// back, uploads and changes nothing.
#[test]
fn turning_under_a_binding_cap_draws_what_no_spares_draws_and_bakes_each_mesh_once() {
    let c = world(256, 16, 256, Topology::Torus);
    let source = Arc::new(source_of(&c, grid([9, 2], 6, 1), 1));
    let views: Vec<(f32, CoreView)> = [0., 35., 0., -35., 0., 35., -35.].into_iter()
        .map(|yaw| (yaw, from_eye([100., 4., 0.], yaw, 0., 90., (320, 320), 80.))).collect();
    // 36 bricks: 36 quads at the coarsest level, 144 at the finest.
    let limits = (80, BIG.1);
    let (mut with, mut without) = (Rig::new(limits, by_level), Rig::new(limits, by_level));
    let mut demoted = 0;
    for (i, (yaw, view)) in views.iter().enumerate() {
        let what = format!("view {i} (yaw {yaw})");
        with.settle(&source, view, &format!("{what}, spares"));
        for _ in 0..64 {
            if without.p.keep(Some(&source), view, without.size, PINNED, Some(limits)) { break; }
            without.picture(&source, view, &format!("{what}, no spares"));
            without_spares(&mut without.p);
        }
        assert!(!without.p.pending(), "{what}: without spares, not settled");
        assert_eq!(with.drawn(), without.drawn(), "{what}: spares change the copies or meshes drawn");
        assert_eq!(with.p.counts.copies_by_level, without.p.counts.copies_by_level, "{what}: levels");
        demoted += with.p.counts.demoted;
        spares_consistent(&with.p, &what);
        // The same view again, chosen afresh three times: nothing to do.
        for n in 0..3 {
            let did = with.picture(&source, view, &format!("{what}, again {n}"));
            assert!(did.asked.is_empty() && did.uploads == 0 && did.changes == 0 && did.released == 0,
                "{what}, again {n}: asked {:?}, {} uploads, {} changes, {} released", did.asked, did.uploads, did.changes, did.released);
            assert_eq!((with.p.counts.baked, with.p.counts.reused), (0, 0), "{what}, again {n}");
        }
    }
    assert!(demoted > 0, "the cap never binds");
    assert_eq!(with.asked_again, 0, "a mesh of an unchanged brick baked again");
    assert!(without.asked_again > 0, "the walk never brings a let-go mesh back: it tests nothing");
}

/// Every copy of a field leaves at once, its meshes together far past the spares' bound and one
/// of them alone past it: the spares keep to the bound and their book stays true, the mesh
/// larger than the bound is not kept, and coming back each copy either takes its mesh back or
/// asks for a bake, never both and never neither.
#[test]
fn a_field_leaving_at_once_keeps_to_the_bound_and_each_returning_copy_is_reused_or_baked() {
    const HUGE: Cell = [12, 0, 4];
    fn quads(k: Key) -> usize {
        if k.0 == HUGE { SPARE_BYTES / 8 + 1 } else { [40, 20, 10][usize::from(k.2)] }
    }
    let c = world(256, 16, 256, Topology::Torus);
    let source = Arc::new(source_of(&c, grid([9, 2], 6, 1), 1));
    let toward = from_eye([100., 4., 0.], 0., 0., 90., (320, 320), 80.);
    let away = from_eye([100., 4., 0.], 180., 0., 90., (320, 320), 80.);
    let mut r = Rig::new(BIG, quads);
    r.settle(&source, &toward, "first look");
    let wanted: BTreeSet<Key> = r.drawn().iter().flat_map(|(o, ms)| ms.iter().map(|m| (o.map(|v| v / SIDE), u64::from(m.2), m.1 as u8))).collect();
    assert!(wanted.len() == 36 && wanted.iter().all(|k| k.2 == 0), "every brick drawn at the finest level: {wanted:?}");
    assert!(36 * 40 * 8 > 2 * SPARE_BYTES, "the field's meshes do not overflow the bound");
    r.picture(&source, &away, "away");
    assert!(r.core.copies.is_empty(), "the turned eye still draws a copy");
    spares_consistent(&r.p, "away");
    let held: BTreeSet<Key> = r.p.spare.iter().map(|(at, s)| (at.0, s.rev, at.1)).collect();
    assert!(!held.is_empty() && held.len() < 36, "{} of 36 meshes kept", held.len());
    assert!(!r.p.spare.contains_key(&(HUGE, 0)), "a mesh larger than the bound is kept");
    let back = r.picture(&source, &toward, "back");
    spares_consistent(&r.p, "back");
    let asked: BTreeSet<Key> = back.asked.iter().copied().collect();
    assert!(asked.is_disjoint(&held), "a kept mesh baked again: {:?}", asked.intersection(&held).collect::<Vec<_>>());
    assert_eq!(asked.union(&held).copied().collect::<BTreeSet<_>>(), wanted, "a returning copy neither reused nor asked for");
    assert_eq!(r.p.counts.reused as usize, held.len(), "kept meshes not taken back");
    r.settle(&source, &toward, "back, settling");
    assert_eq!(r.drawn().len(), 36);
    assert_eq!(r.asked_again as usize, 36 - held.len(), "only the meshes the bound dropped are baked again");
}
