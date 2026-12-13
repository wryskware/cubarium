//! FINE-SPIKE (independent pass): the cover's bricks and ground paint reach the fine pass as
//! a from-scratch build of the final world would put them, a change that comes while a build
//! is in flight is never lost, the bricks go up a bounded share a picture and still converge,
//! and an unchanged world owes nothing.
//!
//! The owner's requirement (2026-12-05): the presenter does work proportional to what changed;
//! assets stay resident on the GPU and are updated in place. Oracles: [`build`] of the final
//! faces with a fresh cache (from scratch) and [`GroundWords::pack`] of its paint; a model of
//! the fine pass's model list (its slots) that the whole list and the puts write, as the
//! presenter's `put_fine_model` does. Mechanism only: no look's numbers.
use super::*;
use cubarium_voxel_flora::FloraConfig;

/// The world the faces sit in (width, height, depth).
const WORLD: (u32, u32, u32) = (64, 12, 4);

/// Faces at `(x, fill)`, on the soil top (`y` 3, `z` 2): springturf (flat paint) below `x`
/// 32, velvetpad (quarter paint) from 32 on, so both kinds of ground paint are in the table.
fn faces(at: &[(u32, f32)]) -> Arc<CoverFaces> {
    let config = FloraConfig::default();
    let faces = at.iter().map(|&(x, fill)| {
        let species = if x < 32 { Species::Springturf } else { Species::Velvetpad };
        let face = FaceIn { site: Site { x, y: 3, z: 2 }, species, cover: 1.0, fill, size: 1.0,
            cured: false, moisture: 1.0, defence: 0.0, stripped: false, parcel: 0.0, colours: colours(&config, species) };
        CoverFace { face, solid: 0b111_111_111 }
    }).collect();
    Arc::new(CoverFaces { faces, width: WORLD.0, height: WORLD.1, depth: WORLD.2, wrap_z: false, tick: 0 })
}

/// A build's bricks as (key, model) and its paint as plain tuples (the paint types have no
/// `PartialEq`), for comparing builds by value.
type Seen = (Vec<(BrickKey, Model)>, Vec<([u32; 3], u32)>, Vec<([u32; 3], [u32; 16])>);

fn seen(b: &Built) -> Seen {
    (b.bricks.iter().map(|x| (x.key, (*x.model).clone())).collect(),
     b.flat.iter().map(|p| (p.site, p.rgba)).collect(),
     b.quarters.iter().map(|q| (q.site, q.rgba)).collect())
}

/// **A change that comes while a build is in flight is built next, and the ground paint
/// comes packed for the world as a from-scratch pack.** Faces F1 polled (a build starts), F2
/// polled at once (the build is still running, or just ended), then polled with F2 until the
/// builder rests (bounded at 60 s: a build of a few bricks takes milliseconds). Exactly two
/// builds come in: F1's, then F2's, each equal by value to a from-scratch build of its faces,
/// each carrying the ground table [`GroundWords::pack`] makes of its paint for the world. More
/// polls with the same F2 start nothing and bring nothing. Rejects a change dropped because it
/// came while busy, a build of stale faces taken as the newest, a ground table packed from
/// another build's paint or not at all, and a builder that rebuilds an unchanged list.
#[test]
fn fine_spike_indep_a_change_while_a_build_is_in_flight_is_built_next() {
    let f1 = faces(&[(1, 1.0), (9, 1.0), (17, 1.0), (33, 1.0)]);
    let f2 = faces(&[(1, 1.0), (9, 0.4), (25, 1.0), (33, 0.5), (41, 1.0)]);
    let mut builder = CoverBuilder::default();
    let mut got = Vec::new();
    got.extend(builder.poll(Some(&f1), Some(WORLD)));
    assert!(got.is_empty() && builder.busy(), "the first poll starts a build and has none to give");
    got.extend(builder.poll(Some(&f2), Some(WORLD)));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while builder.busy() {
        assert!(std::time::Instant::now() < deadline, "the builder did not rest within 60 s ({} builds in)", got.len());
        std::thread::yield_now();
        got.extend(builder.poll(Some(&f2), Some(WORLD)));
    }
    assert_eq!(got.len(), 2, "F1's build and F2's, each once");
    assert_eq!(builder.builds, 2);
    for (built, f, what) in [(&got[0], &f1, "F1"), (&got[1], &f2, "F2")] {
        let fresh = build(f, &mut BrickCache::default()).expect("a from-scratch build");
        assert!(seen(built) == seen(&fresh), "{what}: the build differs from a from-scratch build of its faces");
        let ground = GroundWords::pack(&fresh.flat, &fresh.quarters, WORLD).expect("the paint packs");
        assert!(!ground.words.is_empty(), "fixture: {what} paints the ground");
        assert_eq!(built.ground.as_ref(), Some(&ground), "{what}: the ground table is not the from-scratch pack of its paint");
    }
    for _ in 0..3 {
        assert!(builder.poll(Some(&f2), Some(WORLD)).is_none(), "the same faces again brought a build");
        assert!(!builder.busy(), "the same faces again started a build");
    }
}

/// What the fine pass's model list holds: a model a slot (past the scene's other models).
#[derive(Default)]
struct Pass {
    slots: Vec<Option<Arc<Model>>>,
}

impl Pass {
    fn whole(&mut self, base: usize, models: Vec<Arc<Model>>) {
        self.slots = vec![None; base];
        self.slots.extend(models.into_iter().map(Some));
    }
    fn put(&mut self, at: usize, model: Arc<Model>) {
        if self.slots.len() <= at {
            self.slots.resize(at + 1, None);
        }
        self.slots[at] = Some(model);
    }
}

fn bytes(m: &Model) -> usize {
    m.levels.iter().map(FineLevel::bytes).sum()
}

/// Move a tuft twice inside one brick before the next upload. Like the presenter,
/// give the pass a Model by value, so it cannot keep the cache's Arc<Model> alive.
#[test]
fn cover_handoff_keeps_the_drawn_levels_until_the_newest_build_is_put() {
    let mut cache = BrickCache::default();
    let mut scene = CoverScene::default();
    let mut patch = |x| build(&faces(&[(x, 1.0)]), &mut cache).unwrap();
    let upload = |source: &Model| {
        let mut drawn = source.clone();
        drawn.sort_by_direction();
        assert!(std::ptr::eq(drawn.levels.as_slice(), source.levels.as_slice()),
            "upload copied the prepared level chain");
        drawn
    };

    scene.take(patch(1));
    let first = scene.whole(5).pop().unwrap();
    let drawn = upload(&first);
    let old = Arc::downgrade(&first);
    drop(first);
    let middle = patch(3);
    let skipped = Arc::downgrade(&middle.bricks[0].model);
    scene.take(middle);
    assert!(old.upgrade().is_none(), "the slot retained the old cache entry");
    assert_eq!(scene.owed(), 1);

    let last = patch(6);
    let newest = Arc::downgrade(&last.bricks[0].model);
    scene.take(last);
    assert!(skipped.upgrade().is_none(), "superseded upload retained");
    assert_eq!(scene.instances(5)[0].model, 5);
    assert!(drawn.levels[0].origin[0] < 3.0 && bytes(&drawn) > 0);
    let puts = scene.puts(usize::MAX);
    assert_eq!(puts.len(), 1);
    let (slot, model) = &puts[0];
    assert_eq!(*slot, 0);
    assert!(Arc::ptr_eq(model, &newest.upgrade().unwrap()));
    let mut replacement = upload(model);
    assert!(replacement.levels[0].origin[0] > 3.0);

    // An edit in the pass must never reach the same patch built again from cache.
    let face = replacement.levels[0].faces.pop().unwrap();
    let again = patch(6);
    let cached = &again.bricks[0].model;
    assert!(Arc::ptr_eq(model, cached));
    assert_eq!(cached.levels[0].faces.last(), Some(&face));
    assert_eq!(cached.levels[0].faces.len(), replacement.levels[0].faces.len() + 1);
    scene.take(again);
    assert!(scene.puts(usize::MAX).is_empty());
}

/// One picture's puts at `budget`, written to `pass`: the bytes put. The bytes before its last
/// put stay under the budget (at least one goes up: a brick bigger than the budget alone).
fn picture(scene: &mut CoverScene, pass: &mut Pass, base: usize, budget: usize, what: &str) -> usize {
    let puts = scene.puts(budget);
    let sizes: Vec<usize> = puts.iter().map(|(_, m)| bytes(m)).collect();
    let before_last: usize = sizes.iter().rev().skip(1).sum();
    assert!(before_last < budget, "{what}: {before_last} bytes put before the picture's last put, over the budget {budget} ({sizes:?})");
    for (slot, model) in puts {
        pass.put(base + slot, model);
    }
    sizes.iter().sum()
}

/// The pass draws exactly `final_`'s bricks, each with its model, on distinct slots.
fn holds(scene: &CoverScene, pass: &Pass, base: usize, final_: &Built, what: &str) {
    let instances = scene.instances(base);
    let mut drawn: Vec<(u64, usize)> = instances.iter().map(|i| (i.key, i.model)).collect();
    drawn.sort_unstable();
    let mut want: Vec<u64> = final_.bricks.iter().map(|b| b.key.id()).collect();
    want.sort_unstable();
    assert_eq!(drawn.iter().map(|d| d.0).collect::<Vec<_>>(), want, "{what}: the bricks drawn are not the final build's");
    let mut slots: Vec<usize> = drawn.iter().map(|d| d.1).collect();
    slots.sort_unstable();
    slots.dedup();
    assert_eq!(slots.len(), drawn.len(), "{what}: two bricks drawn from one slot");
    for b in &final_.bricks {
        let slot = drawn.iter().find(|d| d.0 == b.key.id()).expect("drawn").1;
        let held = pass.slots.get(slot).cloned().flatten().unwrap_or_else(|| panic!("{what}: brick {:?}'s slot {slot} holds nothing", b.key));
        assert!(*held == *b.model, "{what}: brick {:?}'s slot holds another model than the final build's", b.key);
    }
}

/// **Bricks go up a bounded share a picture, a build taken mid-way loses nothing, and the
/// pass ends holding the final build.** A first build sent whole; a second (one brick
/// grazed, one gone, three new) put at a budget of about a third of what it owes; after one
/// picture a third build is taken (a brick still owed changed again, a brick already put
/// changed, a brick new in the second build gone, one more new). Pictures run until nothing
/// is owed, at most `owed bytes / budget + 2` of them, each under the budget but for its last
/// put. The pass then draws exactly the third build's bricks, each slot holding that brick's
/// model (equal to a from-scratch build of the third faces). Rejects a put that skips a brick
/// changed again, a gone brick still drawn, a slot shared by two bricks, a picture that sends
/// everything owed at once, and puts that stop before the list is whole.
#[test]
fn fine_spike_indep_puts_stay_within_a_budget_a_picture_and_converge_to_the_final_build() {
    let base = 5;
    let mut cache = BrickCache::default();
    let mut scene = CoverScene::default();
    let mut pass = Pass::default();
    let one = build(&faces(&[(1, 1.0), (9, 1.0), (17, 1.0), (33, 1.0)]), &mut cache).expect("built");
    scene.take(one);
    pass.whole(base, scene.whole(base));

    let two = build(&faces(&[(1, 1.0), (9, 0.5), (25, 1.0), (33, 1.0), (41, 1.0), (49, 1.0)]), &mut cache).expect("built");
    scene.take(two);
    let owed: usize = scene.owed();
    assert!(owed >= 4, "fixture: the second build owes its grazed and new bricks ({owed})");
    let owed_bytes: usize = scene.pending.values().map(|m| bytes(m)).sum();
    let budget = (owed_bytes / 3).max(1);
    let put = picture(&mut scene, &mut pass, base, budget, "the second build's first picture");
    assert!(put < owed_bytes && scene.owed() > 0, "fixture: one picture at a third of the bytes left bricks owed ({put} of {owed_bytes})");

    let third_faces = faces(&[(1, 0.6), (9, 0.3), (33, 1.0), (41, 0.7), (49, 1.0), (57, 1.0)]);
    let three = build(&third_faces, &mut cache).expect("built");
    let final_ = build(&third_faces, &mut BrickCache::default()).expect("from scratch");
    scene.take(three.clone());
    let left: usize = scene.pending.values().map(|m| bytes(m)).sum();
    let cap = left / budget + 2;
    let mut pictures = 0;
    while scene.owed() > 0 {
        pictures += 1;
        assert!(pictures <= cap, "the puts did not converge within {cap} pictures ({} still owed)", scene.owed());
        picture(&mut scene, &mut pass, base, budget, &format!("picture {pictures} after the third build"));
    }
    holds(&scene, &pass, base, &three, "after the third build's puts");
    assert!(seen(&three) == seen(&final_), "the cached build differs from a from-scratch build of the same faces");
    assert!(scene.puts(budget).is_empty(), "puts with nothing owed");
}

/// SUSPECTED DEFECT (fails on the FINE-SPIKE merge, 740f4924e): `CoverScene::take` sets
/// `paint_owed` for every build, so the presenter writes the whole ground table again
/// (`set_ground_words`) after every plant step's build, its paint changed or not.
/// **An unchanged world owes nothing.** A build taken, its bricks sent whole and its paint
/// set (as the presenter does); the next plant step reads the same faces into a new list
/// (as `CoverReader` does at every plant step) and builds them again from the cache. Taking
/// that build owes no brick and no paint: the presenter would upload nothing. Rejects a
/// scene that re-sends unchanged bricks, and one that marks the whole ground table owed
/// (re-sent whole, a few MB on World 5) when its paint did not change.
#[test]
fn fine_spike_indep_an_unchanged_world_owes_no_brick_and_no_paint() {
    let at = [(1, 1.0), (9, 0.5), (33, 1.0), (41, 0.8)];
    let mut cache = BrickCache::default();
    let mut scene = CoverScene::default();
    let mut first = build(&faces(&at), &mut cache).expect("built");
    first.ground = GroundWords::pack(&first.flat, &first.quarters, WORLD).ok();
    scene.take(first);
    let _ = scene.whole(0);
    scene.paint_owed = false; // set by the presenter
    let mut again = build(&faces(&at), &mut cache).expect("built");
    again.ground = GroundWords::pack(&again.flat, &again.quarters, WORLD).ok();
    assert_eq!(again.rebuilt, 0, "fixture: the same faces rebuilt bricks");
    scene.take(again);
    assert_eq!(scene.owed(), 0, "an unchanged build owes bricks");
    assert!(scene.puts(usize::MAX).is_empty(), "an unchanged build put bricks");
    assert!(!scene.paint_owed, "an unchanged build owes the whole ground table again (its paint did not change)");
}
