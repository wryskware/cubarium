//! **APP-SHARES-TESTS (independent pass): the beacons' listed read while a reader holds the
//! cover.** The renderer (or any reader) holding the plant layer's cover makes the next write
//! move it (copy on write). Main's meaning, the reference here: the beacons after any write are
//! the beacons a build from scratch gives over the same view, to the bit, in order, with the same
//! shares and the same answers to every query ([`super::assert_full_build`]). Each case makes
//! one write (or two in one tick) to one input of the beacons between two reads, with the cover
//! held across the write, and compares the cached read with a fresh one. Where the write is a
//! consumer's take, the change list must also have answered (a listed read, not a full build):
//! otherwise the case would not test the splice at all. A view built by hand over another
//! layer's cover or log must be read whole: the cached read equals the fresh one over that view.

use std::sync::Arc;

use super::*;
use cubarium_voxel_flora::{FloraView, RenderCover};

/// The scene and the beacons read from it so far.
struct Run {
    world: World,
    flora: Flora,
    faces: Vec<Face>,
    flowering: Vec<Site>,
    glowcaps: Vec<Site>,
    cached: Beacons,
    rng: Rng,
    /// Reads made without a plant step: each read a tick of its own (the beacons answer a
    /// repeated stamp from memory).
    reads: u64,
}

fn nf() -> f64 {
    crate::FaunaConfig::default().scent.nectar_full
}

impl Run {
    fn new(seed: u64) -> Run {
        let (world, flora, faces, flowering, glowcaps) = spread_scene(seed, 14);
        let mut run = Run { world, flora, faces, flowering, glowcaps, cached: Beacons::default(), rng: Rng(seed ^ 0xa995), reads: 0 };
        run.read("the first read", nf());
        run
    }

    /// The cached read against a build from scratch over the same view (the live view, a new
    /// tick of its own).
    fn read(&mut self, what: &str, nectar_full: f64) {
        self.reads += 1;
        let fv = FloraView { tick: self.flora.tick() + self.reads, ..self.flora.view() };
        let view = self.world.view();
        self.cached.refresh_clocked(&view, &fv, nectar_full, true);
        let mut fresh = Beacons::default();
        fresh.refresh_clocked(&view, &fv, nectar_full, true);
        assert_eq!(fresh.full, 1, "{what}: the fresh read is a build from scratch");
        assert_full_build(&self.cached, &fresh, &self.world, &mut self.rng, what);
    }

    /// `write` with the cover held by a reader (the renderer's publication and a plain share)
    /// across it and the read after it: `(listed reads, full builds)` the read took, and whether
    /// the write moved the held cover.
    fn held(&mut self, what: &str, write: impl FnOnce(&mut World, &mut Flora)) -> (u64, u64, bool) {
        let held = self.flora.shared_cover();
        let picture = RenderCover::default().read(&self.flora);
        let before = (self.cached.listed, self.cached.full);
        write(&mut self.world, &mut self.flora);
        let moved = !std::ptr::eq(Arc::as_ptr(&held), self.flora.view().cover);
        self.read(what, nf());
        drop((held, picture));
        (self.cached.listed - before.0, self.cached.full - before.1, moved)
    }

    /// A covered face in flower holding nectar, other than `not`.
    fn flower(&self, not: &[Face]) -> Face {
        let v = self.flora.view();
        v.cover.flowers().map(|c| c.face).find(|f| !not.contains(f)).expect("fixture: a flower holding nectar")
    }

    /// A covered face with leaf.
    fn leafy(&self) -> Face {
        let v = self.flora.view();
        v.cover.iter().find(|c| c.leafiness > 0.0).map(|c| c.face).expect("fixture: a leafy face")
    }

    /// A plant step with the scene's withdrawals before it (the plants' own growth, flowers
    /// filling and emptying, faces covered and cleared, slots swapped and reused).
    fn step(&mut self) {
        withdraw(&mut self.rng, &mut self.flora, &self.faces, &self.flowering, &self.glowcaps);
        self.world.step();
        self.flora.step_clocked(&mut self.world, 1);
    }
}

/// **Every consumer's take, with the cover held across it: the listed read is a build from
/// scratch, and it was a listed read.** Nectar sipped and drained, leaf cropped, a flower
/// visited (its bloom's members), beads eaten, a patch sipped, a stand's nectar and a glowcap's
/// wood taken (its head may move), and two takes in one tick.
#[test]
fn every_take_under_a_held_cover_is_a_listed_read_equal_to_a_fresh_build() {
    let mut r = Run::new(3);
    // A fruiting face for the bead take (a fixture's spur begins the change list afresh).
    let fruit = r.leafy();
    let (_, _, moved) = r.held("a fixture's fruit spur", |_, f| {
        assert!(f.set_spur(fruit, SpurPhase::Fruit, 1e-4));
    });
    assert!(moved, "the fixture spur moved the held cover");
    let a = r.flower(&[fruit]);
    let b = r.flower(&[fruit, a]);
    let patch: Vec<Face> = r.flora.view().cover.flowers().map(|c| c.face).filter(|f| ![a, b, fruit].contains(f)).take(3).collect();
    assert!(!patch.is_empty(), "fixture: flowers for a patch");
    let stand = *r.flowering.iter().find(|&&s| r.flora.view().stands.iter().any(|t| t.site == s && t.nectar > 0.0)).expect("fixture: a stand in flower");
    let caps = r.glowcaps.clone();
    let leaf = r.leafy();
    type Take = Box<dyn FnOnce(&mut World, &mut Flora)>;
    let takes: Vec<(&str, bool, Take)> = vec![
        ("a sip", true, Box::new(move |_, f| assert!(f.take_nectar(a, 1e-6).is_some()))),
        ("a flower drained", true, Box::new(move |_, f| assert!(f.take_nectar(a, 1e9).is_some()))),
        ("leaf cropped", true, Box::new(move |_, f| assert!(f.crop(leaf, 1e-4).is_some()))),
        ("a flower visited", true, Box::new(move |_, f| assert!(f.visit_face(b)))),
        ("beads eaten", true, Box::new(move |_, f| assert!(f.take_fruit(fruit, 1e9).is_some()))),
        ("a patch sipped", true, Box::new(move |_, f| assert!(f.take_nectar_patch(&patch, 1e9).is_some()))),
        ("a stand's nectar", false, Box::new(move |_, f| assert!(f.take_stand_nectar(stand, 1e9).is_some()))),
        ("a glowcap's wood", false, Box::new(move |_, f| {
            let all = i64::MIN..=i64::MAX;
            assert!(caps.iter().any(|&g| f.take_mycelium(g, 1e-6).is_some() || f.take_foliage_of(g, FaceLayer::Fungus, 1e-6, &all).is_some()), "fixture: a glowcap to graze");
        })),
        ("two takes in one tick", true, Box::new(move |_, f| {
            assert!(f.take_nectar(b, 1e9).is_some());
            assert!(f.crop(leaf, 1e-4).is_some());
        })),
    ];
    for (what, writes_cover, take) in takes {
        let (listed, full, moved) = r.held(what, take);
        assert!(moved || !writes_cover, "{what}: the take moved the held cover (the case is the held one)");
        assert_eq!((listed, full), (1, 0), "{what}: the change list answered");
    }
}

/// **The writes that are not takes, with the cover held across each: a build from scratch.**
/// A flower opened (a fixture's spur), a face covered (a new slot, the blooms regrouped), a
/// vine and its faces cleared by the Map Editor (slots swap-removed) and its slots reused by a
/// vine painted elsewhere, a rock over a flower (terrain and sky), a config with another bloom
/// shape (blooms cut afresh at the next take, which is listed), and another `nectar_full`.
#[test]
fn edits_config_and_terrain_under_a_held_cover_read_as_a_fresh_build() {
    let mut r = Run::new(41);
    let open = r.flora.view().cover.iter().find(|c| c.spur != SpurPhase::Flower).map(|c| c.face).expect("fixture: a face not in flower");
    r.held("a flower opened", |_, f| assert!(f.set_spur(open, SpurPhase::Flower, 2e-4)));
    let vine = r.flora.view().cover.vines()[0].id;
    let free = (0..D)
        .flat_map(|z| (SURFACE_Y + 1..=SURFACE_Y + 6).map(move |y| Face::new(WALL_X, y, z, FaceDir::NegX)))
        .find(|&f| r.flora.view().cover.face(f).is_none())
        .expect("fixture: an uncovered wall face");
    r.held("a face covered", |w, f| assert!(f.cover_face(w, vine, free, 1.0)));
    let root = r.flora.view().cover.vines()[0].root;
    r.held("a vine cleared by the editor", |_, f| assert!(f.clear_vines_at(root) > 0));
    // A new vine on the far side of the wall reuses the slots.
    let far = Site { x: WALL_X + 1, y: SURFACE_Y, z: 3 };
    r.held("a vine painted into the freed slots", |w, f| {
        f.paint_vine(w, far, 1.0).expect("fixture: a vine painted beside the wall");
    });
    let first = r.flora.view().cover.iter().next().unwrap().face;
    r.held("its face in flower", |_, f| assert!(f.set_spur(first, SpurPhase::Flower, 2e-4)));
    r.held("a sip on the new vine", |_, f| assert!(f.take_nectar(first, 1e-6).is_some()));
    let st = *r.flora.view().stands.iter().find(|s| s.nectar > 0.0).expect("fixture: a stand in flower");
    r.held("a rock over a flower", |w, _| {
        w.apply(WorldCommand::SetMaterial { x: i64::from(st.site.x), y: st.site.y + 6, z: st.site.z, material: Material::Rock });
    });
    let mut config = r.flora.config().clone();
    config.latticevine.faces_per_bloom *= 0.5;
    r.held("another bloom shape", |_, f| f.replace_config(config).expect("a valid config"));
    r.held("the first take under the new shape", |_, f| assert!(f.take_nectar(first, 1e-6).is_some()));
    r.read("another nectar_full", nf() * 0.5);
    r.read("nectar_full back", nf());
}

/// **A load, a clone and a change-list rollover, the beacons kept across each.** The loaded
/// and the cloned layer begin new logs: a cursor of the old one must not splice into them. A
/// log past its cap begins afresh. Each read equals a build from scratch.
#[test]
fn a_load_a_clone_and_a_rollover_never_splice_a_foreign_log() {
    let mut r = Run::new(5);
    // First, on the scene's own layer (a clone's crowns name the original's stands until its
    // next refresh, so a clone reads whole until then: speed, not a law here): more takes than the log keeps (2^16), the last few with the cover held.
    let leaf = r.leafy();
    for _ in 0..(1 << 16) + 8 {
        let _ = r.flora.crop(leaf, 1e-12);
    }
    let past = r.held("past the log's cap", |_, f| assert!(f.crop(leaf, 1e-12).is_some()));
    eprintln!("past the cap: {past:?}");
    let (listed, full, _) = r.held("a crop after the rollover", |_, f| assert!(f.crop(leaf, 1e-6).is_some()));
    assert_eq!((listed, full), (1, 0), "the change list answers again after a rollover (whole {})", r.cached.whole);
    let a = r.flower(&[]);
    // Loaded: the same content, its cover unindexed until a take or a step indexes it.
    let bytes = cubarium_voxel_flora::snapshot::encode(&r.flora);
    let held = r.flora.shared_cover();
    r.flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &r.world).expect("the plants load");
    r.read("just loaded, the old beacons kept", nf());
    r.held("a sip on the loaded layer", |_, f| assert!(f.take_nectar(a, 1e-6).is_some()));
    drop(held);
    // A clone carried on; the original drained behind it.
    let mut original = r.flora.clone();
    assert!(original.take_nectar(a, 1e9).is_some());
    let (_, _, moved) = r.held("a sip on the clone", |_, f| assert!(f.take_nectar(a, 1e-6).is_some()));
    assert!(moved, "the clone's write moved the shared cover");
    assert!(original.view().cover.face(a).unwrap().nectar == 0.0 && r.flora.view().cover.face(a).unwrap().nectar > 0.0, "fixture: the two layers differ at the flower");
    std::mem::swap(&mut r.flora, &mut original);
    r.read("back on the original, drained", nf());
}

/// **Plant steps with old covers held across several of them: every tick a build from
/// scratch.** Each held cover is kept for five ticks while the plants grow, flowers fill and
/// empty, faces are covered and cleared; the change list answers most ticks.
#[test]
fn covers_held_across_plant_steps_leave_every_read_a_fresh_build() {
    let mut r = Run::new(77);
    let mut holds: Vec<Arc<cubarium_voxel_flora::Cover>> = Vec::new();
    let mut publication = RenderCover::default();
    let mut pictures = Vec::new();
    let before = r.cached.listed;
    let faces_before = r.flora.view().cover.face_count();
    let mut reshaped = false;
    for tick in 0..70u32 {
        holds.push(r.flora.shared_cover());
        pictures.push(publication.read(&r.flora));
        if holds.len() > 5 {
            holds.remove(0);
            pictures.remove(0);
        }
        let reshapes = r.flora.view().cover.reshapes();
        r.step();
        reshaped |= r.flora.view().cover.reshapes() != reshapes;
        r.read(&format!("tick {tick}"), nf());
    }
    eprintln!("listed {} whole {} full {}; faces {} -> {}", r.cached.listed - before, r.cached.whole, r.cached.full, faces_before, r.flora.view().cover.face_count());
    assert!(reshaped, "fixture: faces were covered or cleared");
    assert!(r.cached.listed - before > 35, "the change list answered most ticks ({} listed)", r.cached.listed - before);
}

/// **A view built by hand over another layer's cover or log is read whole.** The cached
/// beacons last read the live layer; a hand-built view then names a cover where a flower was
/// drained (a clone's), with the clone's log, or with the live log, or with no log, or an old
/// held cover. None may splice the live log: each read equals a build from scratch over that
/// view. A take on the live layer after them is a fresh build too.
#[test]
fn a_hand_built_view_over_another_cover_or_log_is_read_whole() {
    let mut r = Run::new(3);
    let a = r.flower(&[]);
    let old = r.flora.shared_cover();
    let mut other = r.flora.clone();
    assert!(other.take_nectar(a, 1e9).is_some());
    assert!(r.flora.view().cover.face(a).unwrap().nectar > 0.0, "fixture: the live flower holds nectar");
    // The live layer drained too, after `old` was taken: the held cover differs from it.
    let b = r.flower(&[a]);
    assert!(r.flora.take_nectar(b, 1e9).is_some());
    r.read("the live layer, b drained", nf());
    let ov = other.view();
    let cases: [(&str, &cubarium_voxel_flora::Cover, Option<bool>); 4] = [
        ("another layer's cover and log", ov.cover, Some(true)),
        ("another layer's cover with the live log", ov.cover, Some(false)),
        ("another layer's cover with no log", ov.cover, None),
        ("an old held cover with the live log", &*old, Some(false)),
    ];
    for (what, cover, journal) in cases {
        r.reads += 1;
        let live = r.flora.view();
        let fv = FloraView {
            tick: r.flora.tick() + r.reads,
            cover,
            cover_journal: match journal { Some(true) => ov.cover_journal, Some(false) => live.cover_journal, None => None },
            ..live
        };
        let view = r.world.view();
        r.cached.refresh_clocked(&view, &fv, nf(), true);
        let mut fresh = Beacons::default();
        fresh.refresh_clocked(&view, &fv, nf(), true);
        assert_full_build(&r.cached, &fresh, &r.world, &mut r.rng, what);
        assert!(fv.cover_cursor().is_none(), "{what}: a hand-built view gets no cursor");
        // And back on the live layer.
        r.read(&format!("live after {what}"), nf());
    }
}

/// **Faces cleared by their own slice's step, ticks after the terrain edit that made them
/// ineligible: every read a build from scratch.** Rocks are set in front of flowering vine
/// faces; the terrain read builds whole that tick, but each face goes only when its vine's
/// slice steps, later, by swap-removal (another face moved into its slot), with no terrain edit
/// that tick: the change list must carry the slots moved. The cover is held across every step.
#[test]
fn faces_cleared_by_a_later_slice_step_read_as_a_fresh_build() {
    for seed in [3u64, 77] {
        let mut r = Run::new(seed);
        // Four faces not in the last slot (so that each removal swaps another face in), in
        // flower (a fixture's spur where they were not).
        let blocked: Vec<Face> = {
            let v = r.flora.view();
            let n = v.cover.face_count();
            v.cover.iter().take(n.saturating_sub(1)).map(|c| c.face).step_by(2).take(4).collect()
        };
        assert!(blocked.len() >= 3, "fixture {seed}: faces to block ({})", blocked.len());
        for &f in &blocked {
            if r.flora.view().cover.face(f).unwrap().nectar == 0.0 {
                assert!(r.flora.set_spur(f, SpurPhase::Flower, 2e-4));
            }
        }
        for f in &blocked {
            r.world.apply(WorldCommand::SetMaterial { x: i64::from(f.x) - 1, y: f.y, z: f.z, material: Material::Rock });
        }
        r.read(&format!("seed {seed}: the rocks set"), nf());
        let mut later = 0;
        for tick in 0..30u32 {
            let held = r.flora.shared_cover();
            let before = r.flora.view().cover.face_count();
            r.world.step();
            r.flora.step_clocked(&mut r.world, 1);
            later += usize::from(r.flora.view().cover.face_count() < before);
            r.read(&format!("seed {seed} tick {tick}: after the slice steps"), nf());
            drop(held);
        }
        assert!(later > 0, "fixture {seed}: faces cleared by a slice step after the edit tick");
        assert!(blocked.iter().all(|&f| r.flora.view().cover.face(f).is_none()), "fixture {seed}: every blocked face cleared");
    }
}
